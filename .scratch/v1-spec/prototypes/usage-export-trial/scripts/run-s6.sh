#!/bin/bash
D=$1; T=$(cat $WORK/out/token); S=brig-export-trial
p() { $D/scripts/mark.sh "S6 prompt $1 ($2)"; $D/scripts/session.sh say "Reply with exactly: S6-$1" 3 >/dev/null; }
up() { $D/scripts/serve.sh 47931 "$T" >/dev/null; $D/scripts/mark.sh "S6 listener started ($1)"; }
down() { $D/scripts/stop.sh >/dev/null; $D/scripts/mark.sh "S6 listener stopped ($1)"; }
date +%s%3N > $WORK/out/s6.start
down "before the Session starts"
$D/scripts/mark.sh "S6 start (listener down)"
$D/scripts/session.sh start -- --model sonnet --debug-file /tmp/debug-s6.log; sleep 16
p A "listener down since before the start"; sleep 10
up "about 30 s after the Session started"; sleep 8
p B "8 s after the listener came up"; sleep 30
p B2 "45 s after the listener came up"; sleep 12
down "for 1 minute"; sleep 8
p C "10 s into the 1-minute outage"; sleep 22
p D "40 s into the 1-minute outage"; sleep 12
up "after 1 minute"; sleep 8
p E "8 s after it came back"; sleep 30
p E2 "45 s after it came back"; sleep 12
down "for 10 minutes"; sleep 58
p F "1 minute into the 10-minute outage"; sleep 232
p G "5 minutes in"; sleep 232
p H "9 minutes in"; sleep 52
up "after 10 minutes"; sleep 8
p I "8 s after it came back"; sleep 30
p I2 "45 s after it came back"; sleep 52
p I3 "about 2 minutes after it came back"; sleep 12
$D/scripts/mark.sh "S6 asks whether anything went wrong"
$D/scripts/session.sh say "Did anything go wrong in this session so far, such as an error or a warning you were shown? Answer in one sentence." 6
sleep 8; $D/scripts/session.sh screen 60 > $WORK/out/s6-screen.txt
$D/scripts/mark.sh "S6 exit"; $D/scripts/session.sh keys Escape; $D/scripts/session.sh keys "/exit" Enter; sleep 4; $D/scripts/session.sh alive
