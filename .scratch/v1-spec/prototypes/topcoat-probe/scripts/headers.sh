#!/usr/bin/env bash
# Shows status and security-relevant headers for each kind of response.
B=${1:-http://127.0.0.1:47801}
shard=$(curl -sS "$B/" | grep -o '/_topcoat/runtime/shards/[0-9a-f]*' | head -1)
js=$(curl -sS "$B/" | grep -o '/_topcoat/assets/topcoat-[0-9a-f]*\.js' | head -1)
css=$(curl -sS "$B/" | grep -o '/_topcoat/assets/board-[0-9a-f]*\.css' | head -1)
while read -r method path; do
  echo "=== $method $path"
  curl -sS -o /dev/null -D - -X "$method" "$B$path" \
    | grep -i -E "^HTTP|content-security|location|content-type|cache-control|^allow|transfer-encoding|content-length"
done <<LIST
GET /
GET $js
GET $css
POST /approve
POST /api/bump
GET /nope
GET /approve
GET $shard
POST $shard
LIST
echo "=== WebSocket upgrade on /"
curl -sS -m 1 -o /dev/null -D - -H "Connection: Upgrade" -H "Upgrade: websocket" \
  -H "Sec-WebSocket-Version: 13" -H "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==" \
  -H "Sec-WebSocket-Protocol: topcoat-runtime" -H "Origin: $B" "$B/" 2>/dev/null \
  | grep -i -E "^HTTP|content-security|upgrade"
