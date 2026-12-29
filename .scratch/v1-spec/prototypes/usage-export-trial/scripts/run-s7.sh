#!/bin/bash
D=$1
date +%s%3N > $WORK/out/s7.start
$D/scripts/mark.sh "S7 start (long run)"
$D/scripts/session.sh start -- --model sonnet --debug-file /tmp/debug-s7.log; sleep 16
$D/scripts/mark.sh "S7 /brig-work long sent"
tmux -L brig-export-trial send-keys -t main -l "/brig-work long"; sleep 0.5; tmux -L brig-export-trial send-keys -t main Enter
for i in $(seq 1 360); do
  sleep 5
  if tmux -L brig-export-trial capture-pane -p -S -200 -t main | grep -q "BRIG-WORK STAND-IN DONE"; then break; fi
done
$D/scripts/mark.sh "S7 stand-in done seen (loop $i)"
$D/scripts/session.sh wait 40 > $WORK/out/s7-screen.txt
$D/scripts/mark.sh "S7 idle"
