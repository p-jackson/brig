#!/usr/bin/env python3
"""Check 10: does the server ever close a connection that does nothing?

    python3 -I idleconn.py PORT SECONDS silent|handshake

silent:    connect and send nothing at all.
handshake: send the HTTP/2 preface and an empty SETTINGS frame, then nothing
           (server frames, pings included, are never answered).
Prints how long the server kept the connection, up to SECONDS.
"""
import socket
import sys
import time

port, seconds, mode = int(sys.argv[1]), float(sys.argv[2]), sys.argv[3]
sock = socket.create_connection(("127.0.0.1", port), timeout=3)
if mode == "handshake":
    sock.sendall(b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n" + b"\x00\x00\x00\x04\x00\x00\x00\x00\x00")
started = time.monotonic()
sock.settimeout(1)
outcome = f"still open after {seconds:.0f} s"
while time.monotonic() - started < seconds:
    try:
        if not sock.recv(65536):
            outcome = f"closed by the server after {time.monotonic() - started:.1f} s"
            break
    except socket.timeout:
        continue
    except OSError as error:
        outcome = f"reset by the server after {time.monotonic() - started:.1f} s ({error})"
        break
print(f"port {port} {mode}: {outcome}")
