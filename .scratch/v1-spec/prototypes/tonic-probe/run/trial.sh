#!/usr/bin/env bash
# Loopback trial of probe-server / probe-client (tonic 0.14.11 + prost 0.14.6).
# Needs run/build.sh to have been run first (it fills bin/). Uses TCP ports
# 47901-47903 on 127.0.0.1 and unix sockets under run/; port 47999 must have
# no listener. Needs curl, nghttp and python3. Keep the output:
#   run/trial.sh > run/transcript.txt 2>&1
# Takes under three minutes (phase F holds calls for 120 s).
set -u
P=${P:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$P" || exit 1
S=bin/server-alone
C=bin/client-musl
PORT=47901
U=http://127.0.0.1:$PORT
T=trial-token-abc
SOCK=$P/run/host.sock
UX=unix:$SOCK
W=/brig.worker.v1.WorkerService
AUTH="authorization: Bearer $T"
DEAD=http://127.0.0.1:47999
SERVER_PID=""; PHASE=""; ALL_PIDS=""

run() { echo; echo "\$ $*"; "$@"; echo "[exit $?]"; }
start_server() { # phase-name [ENV=val...]
  PHASE=$1; shift
  echo; echo "=================== server phase $PHASE: env [$*] worker=127.0.0.1:$PORT"
  env "$@" "$S" 127.0.0.1:$PORT "$SOCK" "$T" > "run/server-$PHASE.log" 2>&1 &
  SERVER_PID=$!; ALL_PIDS="$ALL_PIDS $SERVER_PID"
  sleep 0.4
}
stop_server() {
  kill "$SERVER_PID"; wait "$SERVER_PID" 2>/dev/null
  echo; echo "------------------- server log, phase $PHASE (run/server-$PHASE.log)"
  cat "run/server-$PHASE.log"
}
# Byte counts of the refusals in a server log: what the service polled from
# the request body, and what the connection had read off its socket by the
# time it closed (large uploads only).
summary() { # log grpc-status label
  grep "AddAttachment.*grpc-status=$2 " "$1" | sed 's/.*body_polled=\([0-9]*\).*/\1/' | sort -n | uniq -c |
    awk -v l="$3" '{ printf "  %s: body_polled=%s in %s refusals\n", l, $2, $1 }'
}
socket_summary() { # log
  grep 'connection closed' "$1" | sed 's/.*socket_read=//' | awk '$1 > 100000' | sort -n |
    awk '{ a[NR] = $1 } END { if (NR) printf "  socket_read at close, connections that uploaded: n=%d min=%d median=%d max=%d\n", NR, a[1], a[int((NR + 1) / 2)], a[NR] }'
}
# One request over cleartext HTTP/2 with curl; prints the response head and trailers.
h2() { # method path content-type printf-format-of-body
  echo; echo "\$ printf '$4' | curl --http2-prior-knowledge -X $1 $U$2 -H 'content-type: $3' -H 'te: trailers' -H '$AUTH' --data-binary @-"
  printf "$4" | curl -sS -v -m 5 --http2-prior-knowledge -X "$1" "$U$2" -H "content-type: $3" -H 'te: trailers' \
    -H "$AUTH" --data-binary @- -o run/curl-body.bin 2>&1 | grep -E '^(< [a-zA-Z]|curl:)' | tr -d '\r'
  echo "[response body: $(wc -c < run/curl-body.bin) bytes]"
}

start_server A
echo "### A1 (check 2) typed unary call with a bearer token, TCP, cleartext HTTP/2 prior knowledge"
run $C $U $T next-task
echo; echo "### A2 (check 2) proxy variables pointing at a dead port"
run env HTTP_PROXY=$DEAD http_proxy=$DEAD HTTPS_PROXY=$DEAD https_proxy=$DEAD ALL_PROXY=$DEAD all_proxy=$DEAD grpc_proxy=$DEAD $C $U $T next-task
echo; echo "### A3 (check 2) host service over the unix socket, no token"
run $C $UX $T --no-token list-tasks
run $C $UX $T --no-token next-task
run $C $UX $T --no-token echo-canon
echo; echo "### A4 (check 3) 1 MiB attachment"
run $C $U $T add-attachment --size 1048576
echo; echo "### A5 (check 4) held 5 s"
run $C $U $T await-decision --hold 5
echo; echo "### A6 (check 5) token check in a tower layer: no token, wrong token; small and 20 MB"
run $C $U $T --no-token next-task
run $C $U $T --no-token add-attachment --size 20000000
run $C $U $T --wrong-token add-attachment --size 20000000
run $C $U $T --no-token --repeat 20 add-attachment --size 20000000
run $C $U $T --wrong-token --repeat 20 add-attachment --size 20000000
echo; echo "### A7 (check 6) over the decode cap (1150976 bytes on the service): 1.2 MB, 3 MB, 20 MB"
run $C $U $T add-attachment --size 1200000
run $C $U $T add-attachment --size 3000000
run $C $U $T add-attachment --size 20000000
run $C $U $T --repeat 20 add-attachment --size 3000000
run $C $U $T --repeat 20 add-attachment --size 20000000
echo; echo "### A8 (check 7) hand-encoded messages through tonic's framing: canonical, unknown field at top level,"
echo "###    unknown field in a nested message (probe.v1 Echo, unix socket), malformed protobuf"
run $C $U $T raw $W/NextTask 0a08776f726b65722d37
run $C $U $T raw $W/NextTask 0a08776f726b65722d377801
run $C $UX $T raw /probe.v1.ProbeService/Echo 22030a0178
run $C $UX $T raw /probe.v1.ProbeService/Echo 22050a01787801
run $C $UX $T raw /probe.v1.ProbeService/Echo 400152016c
run $C $U $T raw $W/NextTask 0affffff
echo; echo "### A9 (check 8) a host-only method on the Worker port, with and without the token"
run $C $U $T list-tasks
run $C $U $T --no-token list-tasks
echo; echo "### A10 (check 9) plain HTTP/1.1 POST to the Worker port"
run curl -sS -i -m 5 --http1.1 -X POST $U$W/NextTask -H 'content-type: application/grpc' -H "$AUTH" --data-binary ''
run curl -sS -i -m 5 --http1.1 --http0.9 -X POST $U$W/NextTask -H 'content-type: application/grpc' -H "$AUTH" --data-binary '' -o run/curl-body.bin
echo "what came back, as hex: $(od -An -tx1 run/curl-body.bin | tr -d '\n')"
run curl -sS -i -m 5 --http2 -X POST $U$W/NextTask -H 'content-type: application/grpc' -H "$AUTH" --data-binary '' -o /dev/null -w 'upgrade attempt: http_version=%{http_version} status=%{http_code}\n'
echo; echo "### A11 (malformed input) gRPC framing by hand over HTTP/2: good frame, other content types, GET,"
echo "###     compressed flag, bad flag, length past the cap, length longer than the body, two messages"
h2 POST $W/NextTask application/grpc '\000\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/proto '\012\010worker-7'
h2 POST $W/NextTask application/proto '\000\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/grpc-web '\000\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/json '{}'
h2 GET $W/NextTask application/grpc '\000\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/grpc '\001\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/grpc '\002\000\000\000\012\012\010worker-7'
h2 POST $W/NextTask application/grpc '\000\000\040\000\000'
h2 POST $W/NextTask application/grpc '\000\000\000\000\020abc'
h2 POST $W/NextTask application/grpc '\000\000\000\000\012\012\010worker-7\000\000\000\000\012\012\010worker-8'
h2 POST $W/NextTask application/grpc ''
echo; echo "### A12 (check 10) SETTINGS the server announces by default (nghttp, first frames only)"
echo; echo "\$ nghttp -nv $U/"
nghttp -nv $U/ 2>&1 | sed -n '/recv SETTINGS frame/,/send SETTINGS frame/p' | sed '$d'
nghttp -nv $U/ 2>&1 | grep -A1 'recv WINDOW_UPDATE'
echo; echo "### A13 (check 12) graceful shutdown with one call in flight on TCP and one on the unix socket"
$C $U $T await-decision --hold 5 > run/inflight-tcp.txt 2>&1 & F1=$!
$C $UX $T --no-token await-decision --hold 5 > run/inflight-unix.txt 2>&1 & F2=$!
ALL_PIDS="$ALL_PIDS $F1 $F2"
sleep 1
echo "\$ kill -TERM $SERVER_PID   (1 s into two 5 s holds)"; kill -TERM "$SERVER_PID"; sleep 0.3
echo "new calls while draining:"
run $C $U $T next-task
run $C $UX $T --no-token list-tasks
wait $F1; RC=$?; echo "in-flight TCP call:  $(cat run/inflight-tcp.txt) [exit $RC]"
wait $F2; RC=$?; echo "in-flight unix call: $(cat run/inflight-unix.txt) [exit $RC]"
wait "$SERVER_PID" 2>/dev/null; echo "server exit status: $?"
echo; echo "------------------- byte counts, phase A (from run/server-A.log; includes the one 1 MiB upload that was accepted)"
summary run/server-A.log 16 "token refused (A6)"
summary run/server-A.log 11 "over the cap (A7)"
socket_summary run/server-A.log
echo; echo "------------------- server log, phase A (run/server-A.log)"
cat run/server-A.log

start_server B BRIG_AUTH=interceptor
echo "### B (check 5) token check as a tonic interceptor attached to the generated service"
run $C $U $T next-task
run $C $U $T --no-token next-task
run $C $U $T --no-token add-attachment --size 20000000
run $C $U $T --wrong-token --repeat 20 add-attachment --size 20000000
echo "a path no service claims, without a token:"
run $C $U $T --no-token list-tasks
stop_server
summary run/server-B.log 16 "token refused by the interceptor"; socket_summary run/server-B.log

start_server B2 BRIG_AUTH=interceptor-layer
echo "### B2 (check 5) the same interceptor placed server-wide with tonic::service::InterceptorLayer"
run $C $U $T next-task
run $C $U $T --no-token add-attachment --size 20000000
run $C $U $T --wrong-token --repeat 20 add-attachment --size 20000000
run $C $U $T --no-token list-tasks
stop_server
summary run/server-B2.log 16 "token refused by the interceptor layer"; socket_summary run/server-B2.log

start_server C BRIG_STRICT=off
echo "### C (check 7) baseline: stock prost decoding, no refusal"
run $C $U $T raw $W/NextTask 0a08776f726b65722d377801
echo "Echo returns what the server decoded: the request below has unknown field 15 inside the nested message"
run $C $UX $T raw /probe.v1.ProbeService/Echo 22050a01787801
run $C $UX $T raw /probe.v1.ProbeService/Echo 400152016c
run $C $U $T raw $W/NextTask 0affffff
stop_server

start_server D BRIG_CAP=split
echo "### D (check 6) per-method cap: 64 KiB for the service, 1150976 bytes for AddAttachment (two instances, split by path)"
run $C $U $T next-task
run $C $U $T next-task --pad 60000
run $C $U $T next-task --pad 100000
run $C $U $T add-attachment --size 1048576
run $C $U $T add-attachment --size 3000000
stop_server

start_server E BRIG_TIMEOUT_SECS=3
echo "### E (check 4) Server::timeout(3 s) against a 5 s hold"
run $C $U $T await-decision --hold 5
run $C $U $T await-decision --hold 2
stop_server

start_server E2
echo "### E2 (check 4) client deadlines against a 5 s hold, server timeout not set"
run $C $U $T --timeout-ms 2000 await-decision --hold 5
run $C $U $T --endpoint-timeout-ms 2000 await-decision --hold 5
stop_server

start_server G BRIG_MAX_CONNS=2 BRIG_MAX_STREAMS=8
echo "### G (check 10) connection cap of 2 in our accept loop; max_concurrent_streams=8"
$C $U $T await-decision --hold 4 > run/cap-1.txt 2>&1 & G1=$!
$C $U $T await-decision --hold 4 > run/cap-2.txt 2>&1 & G2=$!
ALL_PIDS="$ALL_PIDS $G1 $G2"
sleep 0.5
echo "two 4 s holds are open; a third connection:"
run $C $U $T next-task
wait $G1 $G2; cat run/cap-1.txt run/cap-2.txt
echo; echo "\$ nghttp -nv $U/"
nghttp -nv $U/ 2>&1 | sed -n '/recv SETTINGS frame/,/send SETTINGS frame/p' | sed '$d'
stop_server

start_server H BRIG_ACCEPT_HTTP1=1
echo "### H (check 9) the same HTTP/1.1 POST with accept_http1(true)"
run curl -sS -i -m 5 --http1.1 -X POST $U$W/NextTask -H 'content-type: application/grpc' -H "$AUTH" --data-binary ''
run $C $U $T next-task
stop_server

S_SAVED=$S; S=bin/server-router
start_server I
echo "### I (check 13) bin/server-router: built with tonic's router feature (axum); tonic Routes on both listeners"
run $C $UX $T --no-token list-tasks
run $C $UX $T --no-token echo-canon
run $C $UX $T --no-token raw /brig.nope.v1.Nope/Nothing 00
run $C $U $T next-task
run $C $U $T list-tasks
run $C $U $T --no-token list-tasks
stop_server
start_server I2 BRIG_AUTH=interceptor
echo "### I2 (check 5) bin/server-router with the per-service interceptor: a path no service claims, without a token"
run $C $U $T --no-token next-task
run $C $U $T --no-token list-tasks
stop_server
S=$S_SAVED

start_server W BRIG_WINDOW=65535
echo "### W (checks 5, 6) HTTP/2 stream and connection windows lowered from 1 MiB to 65535 bytes"
run $C $U $T add-attachment --size 1048576
run $C $U $T --no-token add-attachment --size 20000000
run $C $U $T add-attachment --size 20000000
stop_server

start_server J
echo "### J (check 10) 3000 malformed requests on one connection, tonic's default settings"
run python3 -I run/resetflood.py $PORT 3000
stop_server
start_server J2 BRIG_MAX_LOCAL_RESETS=1024
echo "### J2 (check 10) the same with http2_max_local_error_reset_streams(Some(1024)), hyper's own default"
run python3 -I run/resetflood.py $PORT 3000
stop_server

# Phase F: two servers side by side. F-default has no keepalive anywhere.
# F-keepalive pings every 5 s from the server (BRIG_KEEPALIVE_SECS=5, timeout
# left at tonic's default 20 s) and its patient client pings every 10 s.
echo; echo "=================== server phase F: 120 s holds, and clients that stop answering"
SOCK2=$P/run/host-f.sock
"$S" 127.0.0.1:47902 "$SOCK2" "$T" > run/server-F-default.log 2>&1 & FD=$!
env BRIG_KEEPALIVE_SECS=5 "$S" 127.0.0.1:47903 "$SOCK2.k" "$T" > run/server-F-keepalive.log 2>&1 & FK=$!
ALL_PIDS="$ALL_PIDS $FD $FK"
sleep 0.4
echo "### F1 (check 4) held 120 s: TCP with all defaults; unix socket with all defaults; TCP with keepalive pings both ways"
$C http://127.0.0.1:47902 $T await-decision --hold 120 > run/hold-default.txt 2>&1 & H1=$!
$C unix:$SOCK2 $T --no-token await-decision --hold 120 > run/hold-unix.txt 2>&1 & H2=$!
$C http://127.0.0.1:47903 $T --keepalive 10 await-decision --hold 120 > run/hold-keepalive.txt 2>&1 & H3=$!
echo "### F2 (check 4) a client frozen with SIGSTOP 1 s into a 120 s hold, on each server"
$C http://127.0.0.1:47902 $T await-decision --hold 120 > run/frozen-default.txt 2>&1 & Z1=$!
$C http://127.0.0.1:47903 $T await-decision --hold 120 > run/frozen-keepalive.txt 2>&1 & Z2=$!
echo "### F3 (check 10) connections that do nothing for 60 s: never speak; or finish the HTTP/2 handshake and go quiet"
for port in 47902 47903; do for mode in silent handshake; do
  python3 -I run/idleconn.py $port 60 $mode > run/idle-$port-$mode.txt 2>&1 & ALL_PIDS="$ALL_PIDS $!"; IDLE_PIDS="${IDLE_PIDS:-} $!"
done; done
ALL_PIDS="$ALL_PIDS $H1 $H2 $H3 $Z1 $Z2"
sleep 1; kill -STOP $Z1 $Z2; echo "frozen at $(date +%T)"
sleep 44
echo "45 s in, 44 s after the freeze. Connections each server has closed so far:"
echo "  default server:   $(grep -c 'connection closed' run/server-F-default.log)"
echo "  keepalive server: $(grep -c 'connection closed' run/server-F-keepalive.log)"
wait $H1; RC=$?; echo "default, TCP:    $(cat run/hold-default.txt) [exit $RC]"
wait $H2; RC=$?; echo "default, unix:   $(cat run/hold-unix.txt) [exit $RC]"
wait $H3; RC=$?; echo "keepalive, TCP:  $(cat run/hold-keepalive.txt) [exit $RC]"
echo "121 s in. Connections each server has closed so far (the frozen clients are still frozen):"
echo "  default server:   $(grep -c 'connection closed' run/server-F-default.log)"
echo "  keepalive server: $(grep -c 'connection closed' run/server-F-keepalive.log)"
kill -KILL $Z1 $Z2; wait $Z1 $Z2 2>/dev/null
wait $IDLE_PIDS
echo "idle connections (47902 = default server, 47903 = server keepalive every 5 s, timeout 20 s):"
cat run/idle-47902-silent.txt run/idle-47902-handshake.txt run/idle-47903-silent.txt run/idle-47903-handshake.txt
sleep 0.3
kill $FD $FK; wait $FD $FK 2>/dev/null
echo; echo "------------------- server log, phase F, default (run/server-F-default.log)"
cat run/server-F-default.log
echo; echo "------------------- server log, phase F, keepalive (run/server-F-keepalive.log)"
cat run/server-F-keepalive.log

rm -f run/idle-*.txt run/curl-body.bin run/inflight-*.txt run/cap-*.txt run/hold-*.txt run/frozen-*.txt "$SOCK" "$SOCK2" "$SOCK2.k"
echo; echo "processes started by this script that are still alive:"
alive=0; for pid in $ALL_PIDS; do kill -0 "$pid" 2>/dev/null && { echo "  $pid"; alive=$((alive+1)); }; done
echo "  count: $alive"
