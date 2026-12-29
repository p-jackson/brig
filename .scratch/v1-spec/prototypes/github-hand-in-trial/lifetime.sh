#!/bin/bash
# fetch a commit id from the Sandbox at the given minute marks; nothing else touches it meanwhile
R=$1; C=$2; LOG=$3; shift 3
start=$(date +%s)
for m in "$@"; do
  while [ $(( $(date +%s) - start )) -lt $(( m * 60 )) ]; do sleep 5; done
  st=$(sbx ls 2>/dev/null | awk '$1=="brig-gh-trial"{print $3,$4}')
  out=$(git -C $R fetch sandbox-brig-gh-trial $C:refs/brig/life/m$m 2>&1); rc=$?
  echo "$(date +%T) +${m}min status=[$st] fetch_exit=$rc $(echo "$out" | tail -1)" >> $LOG
done
