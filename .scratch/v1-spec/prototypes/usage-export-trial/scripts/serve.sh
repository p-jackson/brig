#!/bin/bash
# Start the hardened listener in the background, with the limits of the gRPC trial.
#   serve.sh <port> <token> [VAR=value ...]     e.g. BRIG_LOGS_CAP=2000
# WORK is the scratch build directory: bin/server is the probe's server, and
# out/ gets server.log, exports.jsonl, rows.jsonl, the mode file and the pid.
: "${WORK:?set WORK to the scratch build directory}"
port=$1; token=$2; shift 2
mkdir -p "$WORK/out"
[ -f "$WORK/out/mode" ] || echo ok > "$WORK/out/mode"
env BRIG_KEEPALIVE_SECS=30 BRIG_MAX_STREAMS=8 BRIG_MAX_LOCAL_RESETS=32 BRIG_WINDOW=65535 BRIG_MAX_CONNS=8 \
    BRIG_CAP=split BRIG_PROBE_ON_WORKER=1 BRIG_LOG_AUTH=1 \
    BRIG_OTLP_DUMP="$WORK/out/exports.jsonl" BRIG_OTLP_ROWS="$WORK/out/rows.jsonl" BRIG_OTLP_MODE="$WORK/out/mode" \
    "$@" \
    setsid "$WORK/bin/server" "127.0.0.1:$port" "$WORK/out/host.sock" "$token" >> "$WORK/out/server.log" 2>&1 &
echo $! > "$WORK/out/server.pid"
echo "server pid $(cat "$WORK/out/server.pid") on 127.0.0.1:$port"
