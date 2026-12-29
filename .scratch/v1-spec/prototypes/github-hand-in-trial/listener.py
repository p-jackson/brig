#!/usr/bin/env python3
"""Stand-in for the Coordinator on a Stage move: a request from inside the
Sandbox names a commit, and this process (no terminal) fetches it into a
hidden ref in the registered checkout while the request is still held.

usage: listener.py <checkout> <sandbox-remote> <port> <log>
GET /fetch?commit=<id>&ref=refs/brig/<task>/<change>
"""
import json, subprocess, sys, time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse, parse_qs

checkout, remote, port, log = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]

def git(*args):
    p = subprocess.run(["git", "-C", checkout, *args], capture_output=True, text=True,
                       stdin=subprocess.DEVNULL)
    return {"args": args, "exit": p.returncode, "out": p.stdout, "err": p.stderr}

class H(BaseHTTPRequestHandler):
    def do_GET(self):
        q = parse_qs(urlparse(self.path).query)
        commit, ref = q["commit"][0], q["ref"][0]
        before = git("for-each-ref", "--format=%(refname) %(objectname)")
        t = time.time()
        fetch = git("fetch", remote, f"{commit}:{ref}")
        after = git("for-each-ref", "--format=%(refname) %(objectname)")
        new = sorted(set(after["out"].splitlines()) - set(before["out"].splitlines()))
        body = json.dumps({"fetch": fetch, "seconds": round(time.time() - t, 2),
                           "new_refs": new}, indent=1)
        with open(log, "a") as f:
            f.write(f"--- {time.strftime('%H:%M:%S')} {self.path}\n{body}\n")
        self.send_response(200); self.end_headers(); self.wfile.write(body.encode())
    def log_message(self, *a): pass

HTTPServer(("127.0.0.1", port), H).serve_forever()
