#!/bin/bash
# Stand-in for `brig worker open <worker> --loop`: several `sbx run` sessions, one after
# the other, under this one parent process, which keeps the pane's foreground.
#
#   loop-standin.sh <sandbox> <wait-seconds>...     one more session than waits
#
# A session is ended when the file $END appears (the stand-in for "the Worker no longer
# holds a Task"). It is ended by stopping Claude inside the Sandbox, not by signalling
# `sbx run`, which only detaches the terminal and leaves Claude running.
SB=$1; shift
T="$HOME/.cache/brig-prov-trial"; END="$T/end-session"; LOG="$T/logs/loop.log"
now() { date +%T.%3N; }
state() { sbx ls 2>/dev/null | awk -v s="$SB" '$1==s {print $4}'; }
saved=$(stty -g)
n=0
for wait in "$@" last; do
  n=$((n+1)); rm -f "$END"
  echo "$(now) session $n: sbx run starts (sandbox was $(state))" >> "$LOG"
  sbx run --name "$SB" -- "/brig-work" &
  child=$!
  while kill -0 "$child" 2>/dev/null; do
    if [ -e "$END" ]; then
      rm -f "$END"
      echo "$(now) session $n: ending, TERM to claude inside" >> "$LOG"
      sbx exec "$SB" pkill -TERM -x claude >> "$LOG" 2>&1
    fi
    sleep 0.2
  done
  wait "$child"; rc=$?
  stty "$saved"; printf '\033[?1049l\033[?25h\r\n'
  echo "$(now) session $n: sbx run exited with $rc" >> "$LOG"
  [ "$wait" = last ] && break
  echo "between sessions: waiting ${wait}s"
  for _ in $(seq 1 "$wait"); do sleep 1; s=$(state); [ "$s" != "$prev" ] && echo "$(now) wait: sandbox is $s" >> "$LOG"; prev=$s; done
  prev=
done
echo "loop stand-in finished"
