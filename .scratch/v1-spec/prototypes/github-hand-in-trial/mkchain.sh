#!/bin/bash
# Run inside the Sandbox's clone.
# mkchain.sh <prefix> <n> [base]: n chained branches <prefix>-1..n, one commit each
p=$1; n=$2; base=${3:-origin/main}; prev=$base
for i in $(seq 1 $n); do
  git checkout -q -b $p-$i $prev
  echo "$p layer $i" > $p-$i.txt; git add $p-$i.txt; git commit -q -m "$p: layer $i"
  prev=$p-$i
done
git checkout -q main
