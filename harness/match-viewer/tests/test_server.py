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
        self.assertEqual(by_match["schema_version"], 2)
        frags = sum(r[by_match["columns"].index("frags")]
                    for r in by_match["rows"])
        self.assertEqual(frags, 2)

    def test_record_v2_events(self):
        # Synthetic schema-2: quad span, flag carry -> capture,
        # fire/hit/pickup, attributed frag + teamkill.
        meta = {"t": "meta", "schema": 2, "map": "oa_ctf2",
                "seed": 5, "ticks": 40, "gametype": 4,
                "roster": [{"name": "skelebot", "lib": "c", "skill": 5},
                           {"name": "beret", "lib": "rust", "skill": 2},
                           {"name": "sarge", "lib": "c", "skill": 3}]}
        lines = [json.dumps(meta)]
        for tick in range(1, 41):
            for seat in range(3):
                pw = [0] * 16
                if seat == 0 and 5 <= tick < 25:
                    pw[1] = 99999          # quad
                if seat == 0 and 10 <= tick < 30:
                    pw[8] = 99999          # blue flag carry
                pers = [0] * 16
                pers[3] = [1, 2, 1][seat]  # teams red/blue/red
                if seat == 0 and tick >= 30:
                    pers[14] = 1           # capture (PERS_CAPTURES)
                lines.append(json.dumps({
                    "t": "bot", "tick": tick, "c": seat,
                    "o": [tick * 10.0, seat * 50.0, 0.0],
                    "v": [0.0, 0.0, 0.0], "a": [0.0, 90.0, 0.0],
                    "hp": 100, "armor": 0, "weap": 5,
                    "score": 3 if seat == 0 and tick >= 30 else 0,
                    "ammo": [0] * 16, "pw": pw, "stats": [0] * 16,
                    "pers": pers, "ws": 0, "ef": 0, "pm": 0,
                    "pmf": 0, "ge": 1023}))
        def ev(tick, code, parm=0, other=0, other2=0, client=0,
               weap=5, owner=1023, eid=0):
            return json.dumps({"t": "ev", "tick": tick, "id": eid,
                               "et": 1, "ev": code, "parm": parm,
                               "other": other, "other2": other2,
                               "model": 0, "weap": weap,
                               "owner": owner, "client": client,
                               "o": [1.0, 2.0, 3.0]})
        lines.append(ev(6, 23, client=0))                    # fire
        lines.append(ev(6, 48, parm=1, other=0, eid=99))     # hit flesh
        lines.append(ev(5, 19, parm=28, client=0))           # quad pickup
        lines.append(ev(5, 20, parm=28, client=0))           # global dup
        lines.append(ev(12, 60, parm=6, other=1, other2=0,
                        client=0, eid=98))                   # frag
        lines.append(ev(14, 60, parm=6, other=2, other2=0,
                        client=0, eid=97))                   # teamkill
        store.load_text("\n".join(lines) + "\n", "v2", self.db)
        _, rows = store.query(
            "SELECT type, seat, payload, provenance FROM events "
            "ORDER BY tick, type", db_path=self.db)
        by = {}
        for typ, seat, payload, prov in rows:
            by.setdefault(typ, []).append(
                (seat, json.loads(payload), prov))
        self.assertEqual(by["powerup_start"][0][1]["powerup"], "quad")
        self.assertEqual(by["powerup_start"][0][1]["duration_ticks"], 20)
        self.assertEqual(by["powerup_end"][0][1]["reason"], "expired")
        self.assertEqual(by["flag_pickup"][0][1]["flag_team"], "blue")
        self.assertEqual(by["flag_pickup"][0][1]["duration_ticks"], 20)
        self.assertEqual(len(by["flag_capture"]), 1)
        self.assertEqual(by["objective_complete"][0][1]["objective"],
                         "flag_capture")
        self.assertNotIn("flag_drop", by)
        self.assertEqual(len(by["weapon_fire"]), 1)
        self.assertEqual(by["hit"][0][1]["victim_seat"], 1)
        self.assertEqual(len(by["pickup"]), 1)
        self.assertEqual(by["pickup"][0][1]["item"], "item_quad")
        self.assertEqual(by["frag"][0][1]["means"], "MOD_ROCKET")
        self.assertEqual(by["frag"][0][1]["victim_backend"], "rust")
        self.assertEqual(len(by["teamkill"]), 1)
        self.assertEqual(len(by["death"]), 2)
        summary = store.summary(db_path=self.db)
        cols = summary["columns"]
        self.assertEqual(sum(r[cols.index("captures")]
                             for r in summary["rows"]), 1)
        self.assertEqual(sum(r[cols.index("powerups")]
                             for r in summary["rows"]), 1)

    def test_flag_capture_pers_index(self):
        # Regression: PERS_CAPTURES is pers[14] (bg_public.h
        # persEnum_t), not pers[15] past the enum. The viewer
        # read 15 and reported zero captures in M4. Literal
        # indices here, not store.PERS_CAPTURES, so the fixture
        # pins the wire layout independently of the constant.
        self.assertEqual(store.PERS_CAPTURES, 14)

        def capture_record(index):
            meta = {"t": "meta", "schema": 2, "map": "oa_ctf2",
                    "seed": 5, "ticks": 10, "gametype": 4,
                    "roster": [{"name": "skelebot", "lib": "c",
                                "skill": 5}]}
            lines = [json.dumps(meta)]
            for tick in range(1, 11):
                pw = [0] * 16
                if 2 <= tick <= 6:
                    pw[8] = 99999      # blue flag carry
                pers = [0] * 16
                pers[3] = 1            # red team
                if tick >= 5:          # increments while carrying
                    pers[index] = 1
                lines.append(json.dumps({
                    "t": "bot", "tick": tick, "c": 0,
                    "o": [tick * 10.0, 0.0, 0.0],
                    "v": [0.0, 0.0, 0.0], "a": [0.0, 90.0, 0.0],
                    "hp": 100, "armor": 0, "weap": 5, "score": 0,
                    "ammo": [0] * 16, "pw": pw, "stats": [0] * 16,
                    "pers": pers, "ws": 0, "ef": 0, "pm": 0,
                    "pmf": 0, "ge": 1023}))
            return "\n".join(lines) + "\n"

        def captures(index):
            db = str(Path(self.td.name) / f"cap{index}.db")
            store.load_text(capture_record(index), "cap", db)
            _, rows = store.query(
                "SELECT tick, payload FROM events "
                "WHERE type='flag_capture' ORDER BY tick",
                db_path=db)
            return [(tick, json.loads(payload))
                    for tick, payload in rows]

        fired = captures(14)
        self.assertEqual(len(fired), 1)
        self.assertEqual(fired[0][0], 5)
        self.assertEqual(fired[0][1]["flag_team"], "blue")
        self.assertEqual(fired[0][1]["captures_after"], 1)
        self.assertEqual(captures(15), [])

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
