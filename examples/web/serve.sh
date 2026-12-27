#!/usr/bin/env sh
# Serve the dropkick browser WebAssembly example over local HTTP (avoids file:// CORS)
# and expose a localhost-only Ultimate 64 REST forwarder (/u64/run_prg, /u64/load_prg, /u64/reset).
# Usage: ./examples/web/serve.sh [port]
set -eu

PORT="${1:-8080}"
SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)"
WASM_FILE="$ROOT_DIR/target/wasm32-unknown-unknown/release/dropkick_wasm.wasm"

if [ ! -f "$WASM_FILE" ]; then
  echo "Building dropkick_wasm.wasm..."
  (cd "$ROOT_DIR" && cargo build --release --target wasm32-unknown-unknown -p dropkick-wasm)
fi

echo "Serving dropkick web example at: http://127.0.0.1:${PORT}/examples/web/"
echo "Ultimate 64 proxy active on:     /u64/run_prg, /u64/load_prg, /u64/reset"
echo "Press Ctrl-C to stop."

exec python3 - "$PORT" "$ROOT_DIR" << 'PYEOF'
import functools
import http.server
import json
import re
import sys
import urllib.error
import urllib.request

PORT = int(sys.argv[1])
ROOT = sys.argv[2]
MAX_PRG_BYTES = 128 * 1024
HOST_RE = re.compile(r"^(?:[A-Za-z0-9._-]+|\[[0-9A-Fa-f:]+\])(?::[0-9]{1,5})?$")

ROUTES = {
    ("POST", "/u64/run_prg"): ("POST", "/v1/runners:run_prg"),
    ("POST", "/u64/load_prg"): ("POST", "/v1/runners:load_prg"),
    ("PUT", "/u64/reset"): ("PUT", "/v1/machine:reset"),
}


class DropkickHandler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".mjs": "application/javascript",
    }

    def _send_json(self, code: int, payload: dict) -> None:
        raw = json.dumps(payload).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def _forward_u64(self, method: str) -> None:
        route = ROUTES.get((method, self.path))
        if not route:
            self._send_json(404, {"error": f"Unknown endpoint {method} {self.path}"})
            return

        host = (self.headers.get("X-U64-Host") or "").strip()
        host = host.removeprefix("http://").rstrip("/")
        if not host or not HOST_RE.match(host):
            self._send_json(400, {"error": "Invalid or missing X-U64-Host header"})
            return

        length = int(self.headers.get("Content-Length") or "0")
        if length < 0 or length > MAX_PRG_BYTES:
            self._send_json(413, {"error": f"Payload size {length} exceeds {MAX_PRG_BYTES} bytes"})
            return

        body = self.rfile.read(length) if length > 0 else b""
        up_method, up_path = route
        headers = {"User-Agent": "dropkick-web"}
        if body:
            headers["Content-Type"] = "application/octet-stream"
        pw = self.headers.get("X-Password") or ""
        if pw:
            if any(c in pw for c in ("\r", "\n", "\x00")):
                self._send_json(400, {"error": "Invalid X-Password header"})
                return
            headers["X-Password"] = pw

        req = urllib.request.Request(
            f"http://{host}{up_path}",
            data=body if body else None,
            headers=headers,
            method=up_method,
        )
        try:
            with urllib.request.urlopen(req, timeout=5) as resp:
                resp_body = resp.read(16384).decode("utf-8", errors="replace")
                self._send_json(resp.status, {"ok": True, "status": resp.status, "body": resp_body})
        except urllib.error.HTTPError as e:
            err_body = e.read(4096).decode("utf-8", errors="replace")
            self._send_json(e.code, {"error": f"Ultimate 64 returned HTTP {e.code}", "body": err_body})
        except Exception as e:
            self._send_json(502, {"error": f"Could not reach Ultimate 64 at {host}: {e}"})

    def do_POST(self) -> None:
        self._forward_u64("POST")

    def do_PUT(self) -> None:
        self._forward_u64("PUT")


handler = functools.partial(DropkickHandler, directory=ROOT)
server = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), handler)
try:
    server.serve_forever()
except KeyboardInterrupt:
    pass
PYEOF
