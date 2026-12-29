#!/bin/bash
# Stop the listener that serve.sh started, by its pid.
: "${WORK:?set WORK to the scratch build directory}"
kill "$(cat "$WORK/out/server.pid")" && sleep 0.5 && echo "listener stopped"
