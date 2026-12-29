#!/usr/bin/env bash
# Local (host-only) trial of proto-server / proto-client. One TCP port: 47784.
set -u
P=/tmp/claude-1000/s/302593459325/scratchpad/wire-trial/proto-prototype
cd "$P" || exit 1
S=target/release/proto-server
C=target/x86_64-unknown-linux-musl/release/proto-client
U=http://127.0.0.1:47784
T=trial-token-abc
SOCK=run/host.sock
WP=/brig.worker.v1.WorkerService
AUTH="authorization: Bearer $T"
PROTO="content-type: application/proto"
SERVER_PID=""; PHASE=""

run() { echo; echo "\$ $*"; "$@"; echo "[exit $?]"; }
start_server() { # phase-name worker-addr [ENV=val...]
  PHASE=$1; local addr=$2; shift 2
  echo; echo "=================== server phase $PHASE: env [$*] worker=$addr"
  env "$@" "$S" "$addr" "$SOCK" "$T" > "run/server-$PHASE.log" 2>&1 &
  SERVER_PID=$!
  sleep 0.4
}
stop_server() {
  kill "$SERVER_PID"; wait "$SERVER_PID" 2>/dev/null
  echo; echo "------------------- server log, phase $PHASE (run/server-$PHASE.log)"
  cat "run/server-$PHASE.log"
}

head -c 100000   /dev/urandom > run/blob-100k.bin
head -c 2000000  /dev/urandom > run/blob-2m.bin

start_server A 127.0.0.1:47784
echo "### A1 each subcommand, --direct (connectrpc's own HttpClient)"
run $C $U $T --direct next-task
run $C $U $T --direct await-decision --hold 5
run $C $U $T --direct add-attachment --size 1048576
run $C $U $T --direct add-attachment --size 2000000
echo; echo "### A2 same call over the hand-written transport"
run $C $U $T --direct-raw next-task
echo; echo "### A3 no token: small body, 2 MB body, 20 MB body"
run $C $U $T --direct no-token
run $C $U $T --direct no-token --size 2000000
run $C $U $T --direct no-token --size 20000000
run $C $U $T --direct-raw no-token --size 20000000
echo; echo "### A4 over the per-method limits"
run $C $U $T --direct add-attachment --size 3000000
run $C $U $T --direct add-attachment --size 20000000
run $C $U $T --direct-raw add-attachment --size 20000000
run curl -sS -i -X POST $U$WP/NextTask -H "$PROTO" -H "$AUTH" --data-binary @run/blob-100k.bin
echo; echo "### A5 unknown field, malformed protobuf"
run $C $U $T --direct unknown-field
run curl -sS -i -X POST $U$WP/NextTask -H "$PROTO" -H "$AUTH" --data-binary $'\x0a\xff\xff\xff'
echo; echo "### A6 unix socket (host CLI path): no token needed"
run $C http://brig.host unused-token --unix $SOCK
run $C http://brig.host unused-token --unix $SOCK next-task
run $C http://brig.host unused-token --unix $SOCK unknown-field
echo; echo "### A7 HostService is not reachable on the Worker port"
run $C $U $T --direct list-tasks
run curl -sS -i -X POST $U/brig.host.v1.HostService/ListTasks -H "$PROTO" -H "$AUTH" --data-binary ''
run curl -sS -i -X POST $U/brig.host.v1.HostService/ListTasks -H "$PROTO" --data-binary ''
echo; echo "### A8 HTTP/2 on the Worker port"
run curl -sS -i --http2-prior-knowledge -X POST $U$WP/NextTask -H "$PROTO" -H "$AUTH" --data-binary ''
run curl -sS -i --http2 -X POST $U$WP/NextTask -H "$PROTO" -H "$AUTH" --data-binary '' -o /dev/null -w 'negotiated http_version=%{http_version} status=%{http_code}\n'
echo; echo "### A9 JSON codec, GET, gRPC content type"
run curl -sS -i -X POST $U$WP/NextTask -H 'content-type: application/json' -H "$AUTH" --data-binary '{}'
run curl -sS -i $U$WP/NextTask -H "$AUTH"
run curl -sS -i -X POST $U$WP/NextTask -H 'content-type: application/grpc' -H "$AUTH" --data-binary ''
echo; echo "### A10 no token + unsupported content type + 2 MB body (head-hook placement)"
run curl -sS -i -X POST $U$WP/AddAttachment -H 'content-type: text/plain' -H 'Expect:' --data-binary @run/blob-2m.bin
echo; echo "### A11 proxy variables in the environment are ignored by --direct and --direct-raw"
run env HTTP_PROXY=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 $C $U $T --direct next-task
run env HTTP_PROXY=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 $C $U $T --direct-raw next-task
echo; echo "### A12 client deadline shorter than the hold"
run $C $U $T --direct await-decision --hold 5 --timeout-ms 2000
echo; echo "### A13 host (glibc) build of the client"
run target/release/proto-client $U $T --direct next-task
stop_server

start_server B 127.0.0.1:47784 BRIG_STRICT=off
echo "### B baseline: without the refusal an unknown field is accepted"
run $C $U $T --direct unknown-field
stop_server

start_server C 127.0.0.1:47784 BRIG_STRICT=handler
echo "### C refusal by per-handler helper instead of the interceptor"
run $C $U $T --direct unknown-field
run $C $U $T --direct next-task
stop_server

start_server D 127.0.0.1:47784 BRIG_AUTH=layer
echo "### D bearer check in front of the service instead of in intercept_head"
run $C $U $T --direct next-task
run $C $U $T --direct no-token
run $C $U $T --direct no-token --size 2000000
run curl -sS -i -X POST $U$WP/AddAttachment -H 'content-type: text/plain' -H 'Expect:' --data-binary @run/blob-2m.bin
stop_server

start_server E 127.0.0.1:47784 BRIG_MAX_DEADLINE_SECS=3
echo "### E deadline cap: server max 3 s, client asks for 35 s, hold 5 s"
run $C $U $T --direct await-decision --hold 5
run $C $U $T --direct next-task
stop_server

# Forward proxy test. The proxy takes the one TCP port, so the Worker listener
# (same service, same token check) is bound to a unix socket for this phase.
start_server F unix:$P/run/worker.sock
python3 -I run/fwdproxy.py 47784 run/worker.sock > run/proxy.log 2>&1 &
PROXY_PID=$!
sleep 0.5
echo "### F --proxy: absolute-form request to a forward proxy, no CONNECT"
PX=http://127.0.0.1:47784
FU=http://host.docker.internal:47782
run $C $FU $T --proxy $PX next-task
run $C $FU $T --proxy $PX add-attachment --size 1048576
run $C $FU $T --proxy $PX await-decision --hold 5
run $C $FU $T --proxy $PX no-token
run $C $FU $T --proxy $PX unknown-field
run env http_proxy=$PX $C $FU $T --proxy-from-env next-task
run $C $FU $T --proxy-from-env next-task
kill "$PROXY_PID"; wait "$PROXY_PID" 2>/dev/null
echo; echo "------------------- proxy log (run/proxy.log)"
cat run/proxy.log
stop_server
rm -f run/blob-100k.bin run/blob-2m.bin
echo; echo "leftover processes: $(pgrep -f 'proto-server|fwdproxy.py' | wc -l)"
