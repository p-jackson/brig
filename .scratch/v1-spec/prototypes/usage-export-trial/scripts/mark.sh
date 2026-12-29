#!/bin/bash
# Append a line to the timeline: Unix milliseconds, wall clock, and what happened.
: "${WORK:?set WORK to the scratch build directory}"
echo "$(date +%s%3N) $(date +%H:%M:%S) $*" | tee -a "$WORK/out/timeline.txt"
