"""Test web server with range support, a speed cap and dropped connections."""
import hashlib, os, re, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
ROOT = sys.argv[1]
hits = {}
class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def do_GET(self):
        mode, _, name = self.path.strip("/").partition("/")
        p = os.path.join(ROOT, name)
        if not os.path.isfile(p): self.send_response(404); self.send_header("Content-Length", "0"); self.end_headers(); return
        if mode == "busy": self.send_response(503); self.send_header("Content-Length", "0"); self.end_headers(); return
        data = open(p, "rb").read(); n = len(data)
        rng = re.match(r"bytes=(\d+)-(\d+)?", self.headers.get("Range", "")) if mode != "norange" else None
        a, b = (int(rng[1]), min(int(rng[2] or n - 1), n - 1)) if rng else (0, n - 1)
        self.send_response(206 if rng else 200)
        if rng: self.send_header("Content-Range", f"bytes {a}-{b}/{n}")
        self.send_header("Content-Length", str(b - a + 1)); self.send_header("ETag", '"%s"' % hashlib.md5(data).hexdigest())
        t = {".html": "text/html", ".m3u8": "application/vnd.apple.mpegurl"}.get(os.path.splitext(p)[1], "application/octet-stream")
        self.send_header("Content-Type", t); self.end_headers()
        k = hits[self.path] = hits.get(self.path, 0) + 1
        try:
            for i in range(a, b + 1, 65536):
                if mode == "flaky" and b > a and k % 3 == 0 and i > a + 300000: self.connection.shutdown(2); self.close_connection = True; return
                self.wfile.write(data[i:min(i + 65536, b + 1)])
                if mode == "slow": time.sleep(0.06)
        except OSError: pass
class S(ThreadingHTTPServer):
    def handle_error(self, *a): pass
s = S(("127.0.0.1", 0), H); print(s.server_port, flush=True); s.serve_forever()
