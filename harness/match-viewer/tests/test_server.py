"""Store/CLI/REST tests: bot_id, derived payload pinning, guards."""
import json
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.request
from http.server import ThreadingHTTPServer
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))

import store  # noqa: E402


def record(map_name="aggressor", seed=1, checksum=None, ticks=60):
    meta = {"t": "meta", "schema": 1, "map": map_name, "seed": seed,
            "ticks": ticks, "gametype": 0,
            "roster": [{"name": "skelebot", "lib": "c", "skill": 5},
                       {"name": "beret", "lib": "rust", "skill": 2}]}
    if checksum:
        meta["bsp_checksum"] = checksum
    lines = [json.dumps(meta)]
    for tick in range(1, ticks + 1):
        for seat in range(2):
            hp = 100
            if seat == 1 and tick == 30:
                hp = 0
            if seat == 1 and tick > 30:
                hp = 100
            lines.append(json.dumps({
                "t": "bot", "tick": tick, "c": seat,
                "o": [seat * 100.0 + tick, 0.0, 0.0],
                "v": [20.0, 0.0, 0.0], "a": [0.0, 90.0, 0.0],
                "hp": hp, "armor": 0,
                "weap": 2 if tick < 10 else 5,
                "score": 1 if seat == 0 and tick >= 30 else 0}))
    lines.append(json.dumps({"t": "summary", "scores": [1, 0],
                             "deaths": [0, 1]}))
    return "\n".join(lines) + "\n"


class StoreTest(unittest.TestCase):
    def setUp(self):
        self.td = tempfile.TemporaryDirectory()
        self.db = str(Path(self.td.name) / "t.db")

    def tearDown(self):
        self.td.cleanup()

    def test_bot_id_stable_and_distinct(self):
        a = store.bot_id("aggressor", None, "skelebot")
        self.assertEqual(a, store.bot_id("aggressor", None, "skelebot"))
        self.assertNotEqual(a, store.bot_id("oa_shouse", None, "skelebot"))
        self.assertNotEqual(a, store.bot_id("aggressor", "abc", "skelebot"))
        self.assertNotEqual(a, store.bot_id("aggressor", None, "beret"))

    def test_load_dedupe_and_payload_pinning(self):
        res = store.load_text(record(), "m1", self.db)
        self.assertEqual(len(res["loaded"]), 1)
        again = store.load_text(record(), "m1", self.db)
        self.assertEqual(again["loaded"], [])
        self.assertEqual(len(again["already_present"]), 1)
        cols, rows = store.query(
            "SELECT type, payload, provenance, bot_id FROM events "
            "ORDER BY tick, seat, type", db_path=self.db)
        by_type = {}
        for typ, payload, prov, bot in rows:
            by_type.setdefault(typ, []).append(json.loads(payload))
            self.assertEqual(prov, "derived")
            self.assertTrue(bot)
        # Pinned payload schemas (event schema contract v1).
        self.assertEqual(set(by_type["spawn"][0]), {"x", "y", "z"})
        self.assertEqual(set(by_type["frag"][0]),
                         {"x", "y", "z", "score"})
        self.assertEqual(by_type["frag"][0]["score"], 1)
        self.assertEqual(set(by_type["death"][0]), {"x", "y", "z"})
        self.assertEqual(set(by_type["respawn"][0]), {"x", "y", "z"})
        swap = by_type["weapon_swap"][0]
        self.assertEqual(set(swap), {"x", "y", "z", "from", "to"})
        self.assertEqual((swap["from"], swap["to"]),
                         ("machinegun", "rocket"))

    def test_summary_and_pooled_guard(self):
        store.load_text(record(seed=1), "a", self.db)
        store.load_text(record(map_name="oa_shouse", seed=2), "b", self.db)
        pooled = store.summary(mode="pooled", db_path=self.db)
        maps = {r[0] for r in pooled["rows"]}
        self.assertEqual(maps, {"aggressor", "oa_shouse"})
        by_match = store.summary(mode="match", db_path=self.db)
        self.assertEqual(by_match["schema_version"], 1)
        frags = sum(r[by_match["columns"].index("frags")]
                    for r in by_match["rows"])
        self.assertEqual(frags, 2)

    def test_query_readonly_and_bot_id_aggregate(self):
        store.load_text(record(seed=1), "a", self.db)
        store.load_text(record(seed=2), "b", self.db)
        out = store.query_sql(
            "SELECT bot_id, sum(type='frag') frags FROM events "
            "GROUP BY bot_id ORDER BY frags DESC", self.db)
        self.assertEqual(out["rows"][0][1], 2)
        with self.assertRaises(ValueError):
            store.query_sql("DELETE FROM events", self.db)
        with self.assertRaises(ValueError):
            store.query_sql("SELECT 1; SELECT 2", self.db)

    def test_checksum_warning(self):
        store.load_text(record(checksum="aaa"), "a", self.db)
        res = store.load_text(record(seed=9, checksum="bbb"), "b", self.db)
        self.assertTrue(any("multiple BSP checksums" in w
                            for w in res["warnings"]))

    def test_directory_upload_and_browse(self):
        # Directory-picker upload: multiple records, relative
        # paths preserved as labels, non-record files ignored,
        # reload dedupes (load some / load more).
        files = [
            {"path": "sweep-32/match-0000/record.jsonl",
             "text": record(seed=1)},
            {"path": "sweep-32/match-0001/record.jsonl",
             "text": record(seed=2)},
            {"path": "sweep-32/sweep-summary.json", "text": "{}"},
            {"path": "sweep-32/match-0000/stderr.log", "text": "x"},
        ]
        res = store.load_uploads(files, self.db)
        self.assertEqual(len(res["loaded"]), 2)
        self.assertEqual(res["ignored_files"], 2)
        again = store.load_uploads(files, self.db)
        self.assertEqual(again["loaded"], [])
        self.assertEqual(len(again["already_present"]), 2)
        _, labels = store.query(
            "SELECT label FROM runs ORDER BY seed", db_path=self.db)
        self.assertEqual([r[0] for r in labels],
                         ["sweep-32/match-0000", "sweep-32/match-0001"])
        with self.assertRaises(ValueError):
            store.load_uploads(
                [{"path": "x/summary.json", "text": "{}"}], self.db)
        # In-app browser rooted at cwd, escape refused.
        root = Path(self.td.name)
        (root / "sweep-32" / "match-0000").mkdir(parents=True)
        (root / "sweep-32" / "match-0000" / "record.jsonl").write_text(
            record(seed=3))
        top = store.browse(".", root=str(root))
        self.assertEqual(top["cwd"], str(root.resolve()))
        sweep = [e for e in top["entries"] if e["name"] == "sweep-32"][0]
        self.assertEqual(sweep["records"], 1)
        inner = store.browse("sweep-32", root=str(root))
        self.assertEqual(inner["records_here"], 1)
        self.assertEqual(inner["parent"], ".")
        with self.assertRaises(ValueError):
            store.browse("../..", root=str(root))

    def test_cli_and_rest_acceptance(self):
        rec = Path(self.td.name) / "match-0000"
        rec.mkdir()
        (rec / "record.jsonl").write_text(record())
        viewer = str(HERE / "viewer.py")
        out = subprocess.run(
            [sys.executable, viewer, "load", str(rec), "--db", self.db],
            capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(len(json.loads(out.stdout)["loaded"]), 1)
        out = subprocess.run(
            [sys.executable, viewer, "query",
             "SELECT count(*) FROM events WHERE type='frag'",
             "--db", self.db], capture_output=True, text=True)
        self.assertEqual(json.loads(out.stdout)["rows"], [[1]])
        out = subprocess.run(
            [sys.executable, viewer, "summary", "--db", self.db],
            capture_output=True, text=True)
        self.assertEqual(json.loads(out.stdout)["mode"], "match")
        bad = subprocess.run(
            [sys.executable, viewer, "query", "DELETE FROM runs",
             "--db", self.db], capture_output=True, text=True)
        self.assertEqual(bad.returncode, 2)
        # Same via REST, no session state.
        import server
        server.DB_PATH = self.db
        httpd = ThreadingHTTPServer(("127.0.0.1", 0), server.H)
        port = httpd.server_address[1]
        t = threading.Thread(target=httpd.serve_forever, daemon=True)
        t.start()
        try:
            with urllib.request.urlopen(
                    f"http://127.0.0.1:{port}/api/summary") as r:
                self.assertEqual(json.load(r)["mode"], "match")
            with urllib.request.urlopen(
                    f"http://127.0.0.1:{port}/api/info") as r:
                self.assertIn("cwd", json.load(r))
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/load",
                data=json.dumps({"files": [
                    {"path": "sweep/match-0000/record.jsonl",
                     "text": record(seed=7)},
                    {"path": "sweep/match-0001/record.jsonl",
                     "text": record(seed=8)}]}).encode(),
                headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(req) as r:
                self.assertEqual(len(json.load(r)["loaded"]), 2)
            req = urllib.request.Request(
                f"http://127.0.0.1:{port}/api/query",
                data=json.dumps(
                    {"sql": "SELECT count(*) FROM runs"}).encode(),
                headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(req) as r:
                self.assertEqual(json.load(r)["rows"], [[3]])
        finally:
            httpd.shutdown()


if __name__ == "__main__":
    unittest.main()
