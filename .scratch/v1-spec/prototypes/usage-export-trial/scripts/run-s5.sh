#!/bin/bash
D=$1; T=$(cat $WORK/out/token); S=brig-export-trial
p() { $D/scripts/mark.sh "S5 prompt $1 ($2)"; $D/scripts/session.sh say "Reply with exactly: S5-$1" 3 | grep -c "S5-$1" ; }
mode() { echo "$1" > $WORK/out/mode; $D/scripts/mark.sh "S5 mode $1"; }
$D/scripts/env-block.sh CLAUDE_CODE_ENABLE_TELEMETRY=1 OTEL_LOGS_EXPORTER=otlp OTEL_EXPORTER_OTLP_PROTOCOL=grpc OTEL_EXPORTER_OTLP_ENDPOINT=http://host.docker.internal:47931 "OTEL_EXPORTER_OTLP_HEADERS=authorization=Bearer $T" | cut -c1-60
$D/scripts/mark.sh "S5 start (refusals)"
$D/scripts/session.sh start -- --model sonnet --debug-file /tmp/debug-s5.log; sleep 16
p A ok; sleep 10
mode resource-exhausted; p B resource-exhausted; sleep 12; mode ok; sleep 1; p C ok; sleep 10
mode unavailable; p D unavailable; sleep 12; mode ok; sleep 1; p E ok; sleep 10
$D/scripts/stop.sh; $D/scripts/serve.sh 47931 "$T" BRIG_LOGS_CAP=2000; $D/scripts/mark.sh "S5 listener restarted with a 2000-byte cap"
p F over-cap; sleep 12
$D/scripts/stop.sh; $D/scripts/serve.sh 47931 "$T"; $D/scripts/mark.sh "S5 listener restarted with the default cap"
p G ok; sleep 10
mode partial; p H partial; sleep 12; mode ok; sleep 1; p I ok; sleep 10
mode internal; p J internal; sleep 12; mode ok; sleep 1
$D/scripts/session.sh say "Did anything go wrong in this session so far, such as an error or a warning you were shown? Answer in one sentence." 6
sleep 8
# last: a prompt, then the two-step end about 3 seconds later, before the 5-second batch is due
$D/scripts/mark.sh "S5 prompt K (then pkill 3 s later)"
tmux -L brig-export-trial send-keys -t main -l "Reply with exactly: S5-K"; sleep 0.5; tmux -L brig-export-trial send-keys -t main Enter
sleep 3; $D/scripts/session.sh screen 4; $D/scripts/mark.sh "S5 pkill"; sbx exec $S pkill -TERM -x claude; sleep 1; $D/scripts/mark.sh "S5 sbx stop"; sbx stop $S | tail -1
