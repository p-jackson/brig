#!/bin/bash
# Loopback rehearsal with the probe's own client. rehearse.sh <port> <token>
: "${WORK:?set WORK to the scratch build directory}"; cd "$WORK"
C="bin/client http://127.0.0.1:$1"; T=$2
run() { echo "\$ $*"; "$@"; }
run $C $T export-logs --records 3
run $C $T --no-token export-logs
run $C $T --wrong-token export-logs
run $C $T export-logs --records 3
echo partial > out/mode; run $C $T export-logs
echo resource-exhausted > out/mode; run $C $T export-logs
echo ok > out/mode
run $C $T export-logs --records 2 --pad 3000000
run $C $T raw /opentelemetry.proto.collector.metrics.v1.MetricsService/Export 0a00
run $C $T raw /opentelemetry.proto.collector.trace.v1.TraceService/Export 0a00
run $C $T next-task
run $C $T add-attachment --size 1048576
