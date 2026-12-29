#!/usr/bin/env python3
"""Check 10: how many streams the server will reset for protocol errors on
one connection before it gives up on the client.

Opens one cleartext HTTP/2 connection and sends COUNT requests whose headers
are malformed (no :method). The server answers each with RST_STREAM. h2 counts
these "local error resets" and, if a limit is set, sends GOAWAY
ENHANCE_YOUR_CALM when it is passed.

    python3 -I resetflood.py PORT COUNT
"""
import socket
import struct
import sys

port, count = int(sys.argv[1]), int(sys.argv[2])


def frame(kind, flags, stream, payload=b""):
    return struct.pack(">I", len(payload))[1:] + bytes([kind, flags]) + struct.pack(">I", stream) + payload


sock = socket.create_connection(("127.0.0.1", port), timeout=3)
out = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n" + frame(4, 0, 0)
for i in range(count):
    # HPACK: ":scheme: http", ":path: /" from the static table; END_STREAM | END_HEADERS.
    out += frame(1, 0x05, 2 * i + 1, b"\x86\x84")
try:
    sock.sendall(out)
except OSError as error:
    print(f"send stopped early: {error}")

data = b""
closed = "read timed out with the connection still open"
try:
    while True:
        chunk = sock.recv(65536)
        if not chunk:
            closed = "server closed the connection"
            break
        data += chunk
except socket.timeout:
    pass
except OSError as error:
    closed = f"connection error: {error}"

resets, goaway = 0, None
while len(data) >= 9:
    length = int.from_bytes(data[0:3], "big")
    kind = data[3]
    payload = data[9:9 + length]
    if kind == 3:
        resets += 1
    elif kind == 7 and len(payload) >= 8:
        goaway = (int.from_bytes(payload[0:4], "big") & 0x7FFFFFFF, int.from_bytes(payload[4:8], "big"), payload[8:])
    data = data[9 + length:]

print(f"malformed requests sent: {count}; RST_STREAM frames received: {resets}")
if goaway:
    names = {0: "NO_ERROR", 1: "PROTOCOL_ERROR", 11: "ENHANCE_YOUR_CALM"}
    print(f"GOAWAY received: error={names.get(goaway[1], goaway[1])} last_stream_id={goaway[0]} debug={goaway[2]!r}")
else:
    print("GOAWAY received: none")
print(closed)
