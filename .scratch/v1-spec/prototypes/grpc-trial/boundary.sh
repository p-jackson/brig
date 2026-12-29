#!/usr/bin/env bash
# gRPC trial (ticket 28): the tonic probe's client inside a Sandbox against the
# probe's server on the host, direct path only.
#
#   SBX=brig-grpc-trial ./boundary.sh > out/transcript.txt 2>&1     # about 14 minutes
#   HOLD=20 KA=5 ./boundary.sh                                      # loopback rehearsal, no sbx
#
# With SBX set, the Sandbox must exist, hold the static client at
# /tmp/probe-client, and have network rules for localhost:47911 and
# localhost:47912. The script starts two servers, runs every check, and stops
# the servers by pid. It creates and removes nothing in sbx; the one sbx state
# change it makes is `sbx stop` in the last phase.
set -u
SBX=${SBX:-}
HOLD=${HOLD:-600}
KA=${KA:-30}
P=$(cd "$(dirname "$0")" && pwd)
OUT=$P/out
mkdir -p "$OUT"
S=$P/bin/server
if [ -n "$SBX" ]; then
  IN=(sbx exec "$SBX"); C=/tmp/probe-client; H=host.docker.internal
else
  IN=(); C=$P/bin/client-musl; H=127.0.0.1
fi
PL=47911; PD=47912
UL=http://$H:$PL; UD=http://$H:$PD
T=trial-token-abc
W=/brig.worker.v1.WorkerService
DEAD=http://127.0.0.1:9
PIDS=""

ts() { date +%T.%3N; }
say() { echo; echo "### [$(ts)] $*"; }
run() { echo; echo "\$ $*"; "$@"; echo "[exit $?]"; }
stamp() { python3 -u -c '
import sys, datetime
for line in sys.stdin:
    sys.stdout.write(datetime.datetime.now().strftime("%H:%M:%S.%f")[:-3] + " " + line)
    sys.stdout.flush()'; }
start_server() { # name port [ENV=val...]
  local name=$1 port=$2; shift 2
  echo "[$(ts)] server $name on 127.0.0.1:$port, env [$*]"
  env "$@" "$S" 127.0.0.1:"$port" "$OUT/$name.sock" "$T" > >(stamp > "$OUT/server-$name.log") 2>&1 &
  PIDS="$PIDS $!"
}
summary() { # log grpc-status label
  grep "AddAttachment.*grpc-status=$2 " "$1" | sed 's/.*body_polled=\([0-9]*\).*/\1/' | sort -n | uniq -c |
    awk -v l="$3" '{ printf "  %s: body_polled=%s in %s refusals\n", l, $2, $1 }'
}
socket_summary() { # log
  grep 'connection closed' "$1" | sed 's/.*socket_read=//' | awk '$1 > 100000' | sort -n |
    awk '{ a[NR] = $1 } END { if (NR) printf "  socket_read at close, connections that read over 100 kB: n=%d min=%d median=%d max=%d\n", NR, a[1], a[int((NR + 1) / 2)], a[NR] }'
  grep 'connection closed' "$1" | sed 's/.*socket_read=//' | awk '$1 > 20000 && $1 <= 100000' | sort -n |
    awk '{ a[NR] = $1 } END { if (NR) printf "  socket_read at close, connections that read 20 kB to 100 kB: n=%d min=%d median=%d max=%d\n", NR, a[1], a[int((NR + 1) / 2)], a[NR] }'
}

say "setup: mode=$([ -n "$SBX" ] && echo "Sandbox $SBX" || echo "loopback rehearsal") hold=${HOLD}s keepalive=${KA}s"
sha256sum "$S" "$P/bin/client-musl"
[ -n "$SBX" ] && run "${IN[@]}" sha256sum $C
# L: the limits the Coordinator would set. D: tonic's defaults (token layer, strict codec and size cap still on).
start_server limits $PL BRIG_KEEPALIVE_SECS="$KA" BRIG_MAX_STREAMS=8 BRIG_MAX_LOCAL_RESETS=32 BRIG_WINDOW=65535 BRIG_MAX_CONNS=8 BRIG_CAP=split BRIG_PROBE_ON_WORKER=1
start_server defaults $PD BRIG_PROBE_ON_WORKER=1
sleep 0.6
LL=$OUT/server-limits.log; LD=$OUT/server-defaults.log
head -1 "$LL" "$LD"
echo; echo "\$ nghttp -nv http://127.0.0.1:$PL/   (SETTINGS the limits server announces, from the host)"
nghttp -nv http://127.0.0.1:$PL/ 2>&1 | sed -n '/recv SETTINGS frame/,/send SETTINGS frame/p' | sed '$d'
nghttp -nv http://127.0.0.1:$PL/ 2>&1 | grep -A1 'recv WINDOW_UPDATE'

say "A. where the client runs"
run "${IN[@]}" sh -c 'uname -srm; env | grep -i -E "proxy" | sort; getent hosts host.docker.internal || true'

say "B. held calls of ${HOLD}s, started now and left running while everything else runs"
echo "H1: limits server (server pings every ${KA}s), client sends no pings"
"${IN[@]}" $C $UL $T await-decision --hold "$HOLD" > "$OUT/hold-1.txt" 2>&1 < /dev/null & H1=$!
echo "H2: limits server, client pings every ${KA}s as well"
"${IN[@]}" $C $UL $T --keepalive "$KA" await-decision --hold "$HOLD" > "$OUT/hold-2.txt" 2>&1 < /dev/null & H2=$!
echo "H3: defaults server, no pings from either side"
"${IN[@]}" $C $UD $T await-decision --hold "$HOLD" > "$OUT/hold-3.txt" 2>&1 < /dev/null & H3=$!
HOLD_STARTED=$(date +%s)
sleep 2

for pair in "limits $UL" "defaults $UD"; do
  set -- $pair; NAME=$1; U=$2
  say "C ($NAME). typed unary call with a bearer token; response metadata as the client sees it"
  run "${IN[@]}" $C $U $T --show-metadata next-task
  echo; echo "the same call framed by hand with curl, to show the trailers on the wire"
  run "${IN[@]}" sh -c "printf '\\000\\000\\000\\000\\012\\012\\010worker-7' | curl -sS -v -m 10 --noproxy '*' --http2-prior-knowledge -X POST $U$W/NextTask -H 'content-type: application/grpc' -H 'te: trailers' -H 'authorization: Bearer $T' --data-binary @- -o /tmp/grpc-trial-body.bin 2>&1 | grep -E '^(< [a-zA-Z]|\\* (Connected|using HTTP|Uses proxy)|curl:)' | tr -d '\\r'; echo \"response body: \$(wc -c < /tmp/grpc-trial-body.bin) bytes\""

  say "D ($NAME). proxy variables: as the Sandbox sets them (above), then all pointing at a dead port"
  run "${IN[@]}" env HTTP_PROXY=$DEAD http_proxy=$DEAD HTTPS_PROXY=$DEAD https_proxy=$DEAD ALL_PROXY=$DEAD all_proxy=$DEAD grpc_proxy=$DEAD $C $U $T next-task

  say "E ($NAME). 1 MiB attachment, once with hashes, then 20 times"
  run "${IN[@]}" $C $U $T add-attachment --size 1048576
  START=$(date +%s.%N)
  run "${IN[@]}" $C $U $T --repeat 20 add-attachment --size 1048576
  echo "20 round trips took $(echo "$(date +%s.%N) - $START" | bc) s including one sbx exec"

  say "F ($NAME). a short hold (5 s)"
  run "${IN[@]}" $C $U $T await-decision --hold 5

  say "G ($NAME). token refusals: no token and wrong token, small and 20 MB"
  run "${IN[@]}" $C $U $T --no-token next-task
  run "${IN[@]}" $C $U $T --wrong-token next-task
  run "${IN[@]}" $C $U $T --no-token add-attachment --size 20000000
  run "${IN[@]}" $C $U $T --wrong-token add-attachment --size 20000000
  run "${IN[@]}" $C $U $T --no-token --repeat 20 add-attachment --size 20000000
  run "${IN[@]}" $C $U $T --wrong-token --repeat 20 add-attachment --size 20000000

  say "H ($NAME). over the size cap (1,150,976 bytes for AddAttachment): 1.2 MB, 3 MB, 20 MB"
  run "${IN[@]}" $C $U $T add-attachment --size 1200000
  run "${IN[@]}" $C $U $T add-attachment --size 3000000
  run "${IN[@]}" $C $U $T add-attachment --size 20000000
  run "${IN[@]}" $C $U $T --repeat 20 add-attachment --size 3000000
  run "${IN[@]}" $C $U $T --repeat 20 add-attachment --size 20000000
  [ "$NAME" = limits ] && { echo; echo "limits server only: 100 kB to NextTask, whose cap is 64 KiB (BRIG_CAP=split)"; run "${IN[@]}" $C $U $T next-task --pad 100000; }

  say "I ($NAME). strict codec: canonical, unknown field at top level, canonical nested, unknown field nested, unknown at top level of the nested type, malformed"
  run "${IN[@]}" $C $U $T raw $W/NextTask 0a08776f726b65722d37
  run "${IN[@]}" $C $U $T raw $W/NextTask 0a08776f726b65722d377801
  run "${IN[@]}" $C $U $T raw /probe.v1.ProbeService/Echo 22030a0178
  run "${IN[@]}" $C $U $T raw /probe.v1.ProbeService/Echo 22050a01787801
  run "${IN[@]}" $C $U $T raw /probe.v1.ProbeService/Echo 400152016c
  run "${IN[@]}" $C $U $T raw $W/NextTask 0affffff
  run "${IN[@]}" $C $U $T echo-canon

  say "J ($NAME). a host method on the Worker port, with and without the token"
  run "${IN[@]}" $C $U $T list-tasks
  run "${IN[@]}" $C $U $T --no-token list-tasks
done

say "K. a frozen client: SIGSTOP 3 s into a hold, on both servers, left frozen for $((KA + 35)) s, then killed"
FROZEN_AT=$(ts)
run "${IN[@]}" sh -c "$C $UL $T await-decision --hold 120 & a=\$!; $C $UD $T await-decision --hold 120 & b=\$!; sleep 3; kill -STOP \$a \$b; echo \"frozen at \$(date +%T)\"; sleep $((KA + 35)); echo \"killing at \$(date +%T)\"; kill -KILL \$a \$b; wait \$a; echo \"client on limits server: exit \$?\"; wait \$b; echo \"client on defaults server: exit \$?\""
sleep 1
echo "script froze them at about $FROZEN_AT (+3 s). What each server logged for a dropped handler since then:"
echo "limits:";   grep -E 'DROPPED' "$LL" | tail -2
echo "defaults:"; grep -E 'DROPPED' "$LD" | tail -2

say "B, continued. waiting for the ${HOLD}s holds"
wait $H1; R1=$?; wait $H2; R2=$?; wait $H3; R3=$?
echo "[$(ts)] all three returned, $(( $(date +%s) - HOLD_STARTED )) s after they were started"
echo "H1 (limits, server pings):          $(cat "$OUT/hold-1.txt") [exit $R1]"
echo "H2 (limits, both sides ping):       $(cat "$OUT/hold-2.txt") [exit $R2]"
echo "H3 (defaults, no pings):            $(cat "$OUT/hold-3.txt") [exit $R3]"
echo "server lines for the holds:"
grep -E "await-decision holding ${HOLD}s|await-decision answering after ${HOLD}s|AwaitDecision.* ${HOLD}[0-9]{3}\.[0-9]ms" "$LL" "$LD" | sed "s|$OUT/||"

if [ -n "$SBX" ]; then
  say "L. sbx stop with one held call in flight on each server"
  "${IN[@]}" $C $UL $T await-decision --hold 600 > "$OUT/stop-limits.txt" 2>&1 < /dev/null & X1=$!
  "${IN[@]}" $C $UD $T await-decision --hold 600 > "$OUT/stop-defaults.txt" 2>&1 < /dev/null & X2=$!
  sleep 8
  run sbx ls
  echo; echo "[$(ts)] \$ sbx stop $SBX"
  time sbx stop "$SBX"
  echo "[$(ts)] sbx stop returned"
  wait $X1; R1=$?; wait $X2; R2=$?
  echo "[$(ts)] both sbx exec processes have exited"
  echo "sbx exec on the host, limits call:   [exit $R1] output: $(cat "$OUT/stop-limits.txt")"
  echo "sbx exec on the host, defaults call: [exit $R2] output: $(cat "$OUT/stop-defaults.txt")"
  sleep 1
  echo "limits server, last lines:";   tail -4 "$LL"
  echo "defaults server, last lines:"; tail -4 "$LD"
  run sbx ls

  say "M. first calls after the stop (sbx exec starts the Sandbox again)"
  echo "[$(ts)]"
  time "${IN[@]}" $C $UL $T next-task
  echo "[$(ts)]"
  run "${IN[@]}" $C $UD $T next-task
  run "${IN[@]}" $C $UL $T add-attachment --size 1048576
  run "${IN[@]}" $C $UL $T await-decision --hold 5
  run "${IN[@]}" ls -la /tmp/probe-client
fi

say "N. totals from the server logs"
for pair in "limits $LL" "defaults $LD"; do
  set -- $pair
  echo "$1 server:"
  echo "  requests by HTTP version and :authority:"; grep -o 'HTTP/[0-9.]* authority=[^ ]*' "$2" | sort | uniq -c | sed 's/^/  /'
  echo "  connections by peer address:"; grep -o 'connection is from [0-9a-f.:]*' "$2" | sed 's/:[0-9]*$//' | sort | uniq -c | sed 's/^/  /'
  echo "  requests by path and outcome:"; grep -o ' /[A-Za-z0-9./]* .*grpc-status=[^ ]*' "$2" | sed 's/ content-type=[^ ]*//; s/ -> / /' | sort | uniq -c | sed 's/^/  /'
  summary "$2" 16 "token refused"
  summary "$2" 11 "over the cap"
  socket_summary "$2"
done

say "stopping the servers"
for pid in $PIDS; do kill "$pid" 2>/dev/null; done
sleep 1
for pid in $PIDS; do kill -0 "$pid" 2>/dev/null && echo "still running: $pid"; done
echo "listeners left on $PL/$PD: $(ss -ltn 2>/dev/null | grep -c -E ":($PL|$PD) ")"
rm -f "$OUT"/*.sock
echo "[$(ts)] done"
