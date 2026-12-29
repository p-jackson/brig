#!/bin/bash
# Loopback rehearsal of refusals and an outage with the bundled exporter library.
cd "$(dirname "$0")"
PORT=47931; TOKEN=rehearsal-token
export OTEL_EXPORTER_OTLP_PROTOCOL=grpc OTEL_EXPORTER_OTLP_ENDPOINT=http://127.0.0.1:$PORT
say() { echo "$(date +%s%3N) == $*"; }
stop() { kill "$(cat out/server.pid)"; sleep 0.5; }
: > out/rows.jsonl; echo ok > out/mode
say "A: good token, 64 s; refusal at 12-24 s, listener down at 30-45 s"
( cd js && OTEL_EXPORTER_OTLP_HEADERS="authorization=Bearer $TOKEN" node emit.mjs 62 a > ../out/js-a.log 2>&1 ) &
sleep 12; echo resource-exhausted > out/mode; say "mode resource-exhausted"
sleep 12; echo ok > out/mode; say "mode ok"
sleep 6; stop; say "listener stopped"
sleep 15; ./serve.sh $PORT $TOKEN; say "listener started"
wait
say "B: wrong token, 14 s"
( cd js && OTEL_EXPORTER_OTLP_HEADERS="authorization=Bearer wrong" node emit.mjs 14 b > ../out/js-b.log 2>&1 )
say "C: header written as Authorization, 8 s"
( cd js && OTEL_EXPORTER_OTLP_HEADERS="Authorization=Bearer $TOKEN" node emit.mjs 8 c > ../out/js-c.log 2>&1 )
say "D: cap of 100 bytes, 14 s"
stop; ./serve.sh $PORT $TOKEN BRIG_LOGS_CAP=100
( cd js && OTEL_EXPORTER_OTLP_HEADERS="authorization=Bearer $TOKEN" node emit.mjs 14 d > ../out/js-d.log 2>&1 )
say "E: gzip, 8 s"
stop; ./serve.sh $PORT $TOKEN
( cd js && OTEL_EXPORTER_OTLP_COMPRESSION=gzip OTEL_EXPORTER_OTLP_HEADERS="authorization=Bearer $TOKEN" node emit.mjs 8 e > ../out/js-e.log 2>&1 )
say done
