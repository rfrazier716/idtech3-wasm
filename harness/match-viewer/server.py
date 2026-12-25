#!/usr/bin/env python3
"""Match viewer REST server + presentation (issue #18).

Thin HTTP layer over store.py, the core library: no session
state server-side, selection/slice (region, filters, summary
mode) is passed per request, enabled runs persist in the DB
cache. The deployment contains no match data; matches load at
runtime from the site or API. The same core backs the CLI
(viewer.py load|runs|query|summary) for agents without a
server, and a future MCP wrapper would be equally thin.

Run: python3 harness/match-viewer/viewer.py serve [--port 8765]
     python3 harness/match-viewer/server.py [--port 8765] [--db PATH]
"""
import argparse
import gzip
import os
import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import store  # noqa: E402

DB_PATH = None


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send_json(self, obj, code=200):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def body_json(self):
        n = int(self.headers.get("Content-Length", 0))
        return json.loads(self.rfile.read(n) or b"{}")

    def do_GET(self):
        u = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        try:
            if u.path == "/":
                body = (HERE / "static" / "index.html").read_bytes()
                self.send_response(200)
                self.send_header("Content-Type", "text/html; charset=utf-8")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            elif u.path == "/api/info":
                self.send_json({"cwd": os.getcwd(),
                                "db": str(DB_PATH or store.DEFAULT_DB),
                                "relative_paths": "load paths resolve "
                                "against cwd, the server working "
                                "directory"})
            elif u.path == "/api/browse":
                self.send_json(store.browse(q.get("path", ".")))
            elif u.path == "/api/runs":
                self.send_json(store.runs(DB_PATH))
            elif u.path.startswith("/api/map/"):
                name = u.path.rsplit("/", 1)[1]
                f = HERE / "maps" / f"{name}.json"
                if not f.is_file():
                    self.send_json(
                        {"error": f"no prebaked geometry for {name}"}, 404)
                else:
                    body = gzip.compress(f.read_bytes())
                    self.send_response(200)
                    self.send_header("Content-Type", "application/json")
                    self.send_header("Content-Encoding", "gzip")
                    self.send_header("Content-Length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
            elif u.path == "/api/summary":
                self.send_json(store.summary(
                    int(q.get("t0", 0)), int(q.get("t1", 10**9)),
                    q.get("mode", "match"), DB_PATH))
            elif u.path == "/api/events":
                self.send_json(store.events_slice(
                    int(q.get("t0", 0)), int(q.get("t1", 10**9)),
                    q.get("run", ""), q.get("search", ""),
                    q.get("type", ""), db_path=DB_PATH))
            elif u.path == "/api/markers":
                self.send_json(store.markers(
                    int(q.get("t0", 0)), int(q.get("t1", 10**9)), DB_PATH))
            elif u.path == "/api/positions":
                self.send_json(store.positions(
                    q["run"], int(q["tick"]), DB_PATH))
            elif u.path == "/api/tracks":
                self.send_json(store.tracks(q["run"], DB_PATH))
            else:
                self.send_json({"error": "not found"}, 404)
        except Exception as e:
            self.send_json({"error": str(e)}, 400)

    def do_POST(self):
        u = urlparse(self.path)
        try:
            body = self.body_json()
            if u.path == "/api/load":
                if "files" in body:  # directory-picker upload
                    self.send_json(store.load_uploads(
                        body["files"], DB_PATH))
                elif "text" in body:  # site file-picker upload
                    self.send_json(store.load_text(
                        body["text"], body.get("label", "upload"), DB_PATH))
                else:
                    self.send_json(store.load_path(body["path"], DB_PATH))
            elif u.path == "/api/query":
                self.send_json(store.query_sql(body["sql"], DB_PATH))
            elif u.path.startswith("/api/runs/") and \
                    u.path.endswith("/enabled"):
                self.send_json(store.set_enabled(
                    u.path.split("/")[3], body["enabled"], DB_PATH))
            else:
                self.send_json({"error": "not found"}, 404)
        except Exception as e:
            self.send_json({"error": str(e)}, 400)


def serve(port=8765, db_path=None):
    global DB_PATH
    DB_PATH = db_path
    with store.db(DB_PATH):
        pass
    print(f"match viewer: http://localhost:{port}  "
          f"db={DB_PATH or store.DEFAULT_DB}  cwd={os.getcwd()} "
          f"(relative load paths resolve against cwd)")
    ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--db", default=None)
    args = ap.parse_args()
    serve(args.port, args.db)
