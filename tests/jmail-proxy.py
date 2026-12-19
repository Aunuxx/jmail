"""Logging reverse proxy for debugging JMAP clients against a local Worker.

Relays every request to the Worker and appends the request/response bodies to
a log file.  The session document's absolute URLs are rewritten to point back at
this proxy, otherwise a client that caches `apiUrl` from the session response
sends its method calls straight to the Worker and none of that traffic is logged.

Usage:
    python3 tests/jmail-proxy.py [listen_port] [upstream_port] [log_path]

Defaults: listen 8791, upstream 8790, log .scratch/jmail-proxy.log
"""
import http.client
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LISTEN_PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8791
UPSTREAM_PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 8790
UPSTREAM = ("127.0.0.1", UPSTREAM_PORT)

_repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
LOG_PATH = (
    sys.argv[3]
    if len(sys.argv) > 3
    else os.path.join(_repo_root, ".scratch", "jmail-proxy.log")
)


def log(*parts):
    os.makedirs(os.path.dirname(LOG_PATH), exist_ok=True)
    with open(LOG_PATH, "a", buffering=1) as handle:
        handle.write(" ".join(str(part) for part in parts) + "\n")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _relay(self, body):
        conn = http.client.HTTPConnection(*UPSTREAM, timeout=60)
        headers = {k.title(): v for k, v in self.headers.items()}
        headers.pop("Host", None)
        headers["Host"] = "%s:%d" % UPSTREAM
        conn.request(self.command, self.path, body=body, headers=headers)
        resp = conn.getresponse()
        if self.path.startswith("/.well-known/") or self.command == "POST":
            log(">>> %s %s" % (self.command, self.path))
            if body:
                log("    req: %s" % body.decode("utf-8", "replace"))
        payload = resp.read()
        log("<<< %s %s -> %d" % (self.command, self.path, resp.status))
        if self.path.startswith("/.well-known/"):
            # The client follows the absolute URLs in the session document, so
            # they must point back here or the POSTs bypass this log.
            try:
                doc = json.loads(payload)
            except ValueError:
                doc = None
            if isinstance(doc, dict):
                for key in ("apiUrl", "downloadUrl", "uploadUrl", "eventSourceUrl"):
                    if isinstance(doc.get(key), str):
                        doc[key] = doc[key].replace(
                            "http://127.0.0.1:%d" % UPSTREAM_PORT,
                            "http://127.0.0.1:%d" % LISTEN_PORT,
                        )
                payload = json.dumps(doc).encode()
        if self.command == "POST":
            log("    res: %s" % payload.decode("utf-8", "replace")[:6000])
        self.send_response(resp.status)
        for key, value in resp.getheaders():
            if key.lower() in ("transfer-encoding", "connection", "content-length"):
                continue
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)
        conn.close()

    def do_GET(self):
        self._relay(None)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        self._relay(self.rfile.read(length))

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", LISTEN_PORT), Handler).serve_forever()