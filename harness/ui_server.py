#!/usr/bin/env python3
"""Harness UI server: baseline vs candidate, frame-by-frame.

Serves harness/ui/ at /, baseline dist at /baseline/, candidate
dist at /candidate/. Stdlib only. Defaults: baseline =
loop/.reference-dist (frozen all-C reference) if present else dist/;
candidate = dist/.

  python3 harness/ui_server.py [--port 8940]
      [--baseline-dist DIR] [--candidate-dist DIR]
Then open the printed URL. Both panes run the same seeded demo
(demo088-test1, seed 1337, harness pack) paused at the first ledger
sample; step 1/10/30 frames or auto-run from the controls.
"""
import argparse
import mimetypes
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import unquote, urlparse

ROOT = Path(__file__).resolve().parent.parent
UI = Path(__file__).resolve().parent / "ui"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--port", type=int, default=8940)
    ref = ROOT / "loop" / ".reference-dist"
    ap.add_argument("--baseline-dist",
                    default=str(ref if (ref / "ioquake3.js").exists()
                                else ROOT / "dist-debug"))
    ap.add_argument("--candidate-dist", default=str(ROOT / "dist-debug"))
    args = ap.parse_args()
    mounts = {"/baseline/": Path(args.baseline_dist),
              "/candidate/": Path(args.candidate_dist)}
    for name, d in mounts.items():
        if not (d / "ioquake3.js").exists():
            print(f"warning: {name} -> {d} has no ioquake3.js; "
                  "build first (./tools/build.sh)")

    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_GET(self):
            path = unquote(urlparse(self.path).path)
            if path == "/":
                return self.serve(UI / "index.html")
            if path == "/pane.html":
                return self.serve(UI / "pane.html")
            for prefix, base in mounts.items():
                if path.startswith(prefix):
                    target = (base / path[len(prefix):]).resolve()
                    if base.resolve() in target.parents or \
                            target == base.resolve():
                        return self.serve(target)
                    break
            self.send_error(404)

        def serve(self, target: Path):
            if not target.is_file():
                return self.send_error(404, str(target))
            data = target.read_bytes()
            ctype = mimetypes.guess_type(target.name)[0] or \
                "application/octet-stream"
            if target.suffix == ".wasm":
                ctype = "application/wasm"
            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(data)

    srv = ThreadingHTTPServer(("127.0.0.1", args.port), H)
    print(f"harness UI: http://localhost:{args.port}/", flush=True)
    print(f"  baseline:  {args.baseline_dist}")
    print(f"  candidate: {args.candidate_dist}")
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
