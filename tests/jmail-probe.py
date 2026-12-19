"""Response-shape probe for debugging strict JMAP clients.

Relays to the Worker, but answers POST requests with the bytes of a canned
response file when one is present.  That lets you bisect which field of a server
response makes a strict client's parser reject it, without rebuilding the Worker.

Usage:
    python3 tests/jmail-probe.py [listen_port] [upstream_port] [canned_path]

Defaults: listen 8792, upstream 8790, canned .scratch/jmail-probe-response.json
When the canned file is absent the proxy behaves as a plain relay.
"""
import http.client
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LISTEN_PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8792
UPSTREAM_PORT = int(sys.argv[2]) if len(sys.argv) > 2 else 8790
UPSTREAM = ("127.0.0.1", UPSTREAM_PORT)

_repo_root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CANNED_PATH = (
    sys.argv[3]
    if len(sys.argv) > 3
    else os.path.join(_repo_root, ".scratch", "jmail-probe-response.json")
)


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def _relay(self, body, canned=None):
        conn = http.client.HTTPConnection(*UPSTREAM, timeout=60)
        headers = {k.title(): v for k, v in self.headers.items()}
        headers.pop("Host", None)
        headers["Host"] = "%s:%d" % UPSTREAM
        conn.request(self.command, self.path, body=body, headers=headers)
        resp = conn.getresponse()
        payload = resp.read()
        conn.close()
        if canned is not None:
            payload = canned
        if self.path.startswith("/.well-known/"):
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
        self.send_response(resp.status)
        for key, value in resp.getheaders():
            if key.lower() in ("transfer-encoding", "connection", "content-length"):
                continue
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self._relay(None)

    def do_POST(self):
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length)
        canned = None
        try:
            with open(CANNED_PATH, "rb") as handle:
                canned = handle.read()
        except OSError:
            pass
        self._relay(body, canned)

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    ThreadingHTTPServer(("127.0.0.1", LISTEN_PORT), Handler).serve_forever()