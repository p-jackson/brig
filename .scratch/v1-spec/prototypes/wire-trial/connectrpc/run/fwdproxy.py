"""Minimal forward HTTP proxy for the local --proxy test (stdlib only).

Listens on TCP, accepts only absolute-form requests (no CONNECT), prints what
it received, and forwards the request in origin-form to ONE fixed upstream
unix socket (the trial may use a single TCP port, and this proxy has it).
"""
import socket, socketserver, sys

LISTEN, UPSTREAM = ("127.0.0.1", int(sys.argv[1])), sys.argv[2]

class Handler(socketserver.StreamRequestHandler):
    def handle(self):
        request_line = self.rfile.readline().decode("latin-1").rstrip("\r\n")
        method, target, version = request_line.split(" ")
        headers = []
        while (line := self.rfile.readline().decode("latin-1").rstrip("\r\n")):
            headers.append(line)
        names = {h.split(":")[0].lower(): h.split(":", 1)[1].strip() for h in headers}
        print(f"proxy: got {request_line!r} host={names.get('host')!r} "
              f"content-length={names.get('content-length')!r} "
              f"authorization={'present' if 'authorization' in names else 'absent'}", flush=True)
        if method == "CONNECT" or not target.startswith("http://"):
            self.wfile.write(b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n")
            print("proxy: refused (not absolute-form http://)", flush=True)
            return
        path = "/" + target[len("http://"):].split("/", 1)[1]
        body = self.rfile.read(int(names.get("content-length", "0")))
        head = "\r\n".join([f"{method} {path} {version}", *headers, "connection: close", "", ""])
        with socket.socket(socket.AF_UNIX) as upstream:
            upstream.connect(UPSTREAM)
            upstream.sendall(head.encode("latin-1") + body)
            relayed = 0
            while (chunk := upstream.recv(65536)):
                self.wfile.write(chunk)
                relayed += len(chunk)
        print(f"proxy: forwarded as {method} {path}, relayed {relayed} response bytes", flush=True)

socketserver.ThreadingTCPServer.allow_reuse_address = True
with socketserver.ThreadingTCPServer(LISTEN, Handler) as server:
    print(f"proxy: listening on {LISTEN[0]}:{LISTEN[1]} -> unix:{UPSTREAM}", flush=True)
    server.serve_forever()
