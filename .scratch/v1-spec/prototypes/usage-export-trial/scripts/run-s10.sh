#!/bin/bash
D=$1
date +%s%3N > $WORK/out/s10.start
$D/scripts/mark.sh "S10 start (default model; long idle)"
$D/scripts/session.sh start -- --debug-file /tmp/debug-s10.log; sleep 16
$D/scripts/session.sh screen 8 > $WORK/out/s10-banner.txt
$D/scripts/mark.sh "S10 prompt 1"; $D/scripts/session.sh say "Reply with exactly: S10-ONE" 3 >/dev/null
$D/scripts/mark.sh "S10 idle begins"
sleep 2100
$D/scripts/mark.sh "S10 prompt 2 (after 35 idle minutes)"; $D/scripts/session.sh say "Reply with exactly: S10-TWO" 3 >/dev/null
sleep 12
$D/scripts/mark.sh "S10 prompt 3"; $D/scripts/session.sh say "Reply with exactly: S10-THREE" 3 >/dev/null
sleep 10; $D/scripts/session.sh screen 30 > $WORK/out/s10-screen.txt
$D/scripts/mark.sh "S10 exit"; $D/scripts/session.sh keys Escape; $D/scripts/session.sh keys "/exit" Enter; sleep 5; $D/scripts/session.sh alive
