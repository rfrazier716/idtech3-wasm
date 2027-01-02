import importlib.util
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "jank_hunt",
    Path(__file__).resolve().parent.parent / "jank-hunt.py",
)
jank_hunt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(jank_hunt)


def make_bundle(event: dict, engine_rows: list[dict]) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("manifest.json", json.dumps({"version": 1, "jankEvent": event}))
        zf.writestr("jank.json", json.dumps([event]))
        zf.writestr("frames.json", json.dumps([{"frame": 1, "atMs": 10, "intervalMs": 16.7, "workMs": 2.0}]))
        zf.writestr("console.log", "[frame 1 +10.0ms] boot ok\n")
        zf.writestr("engine.jsonl", "\n".join(json.dumps(r) for r in engine_rows) + "\n")
    return buf.getvalue()


class TestJankHunt(unittest.TestCase):
    def test_unpack_bundle_writes_queryable_files_and_classifies(self):
        with tempfile.TemporaryDirectory() as tmp:
            dump_dir = Path(tmp) / "dump-001"
            bundle = make_bundle(
                {
                    "frame": 120,
                    "intervalMs": 64.0,
                    "budgetMs": 29.0,
                    "baselineMs": 16.7,
                    "workMs": 58.0,
                    "idleMs": 6.0,
                    "classification": "engine_work",
                    "phasesMs": {"drain": 1.0, "step": 55.0, "execute": 2.0},
                    "storageReads": [],
                },
                [
                    {"frame": 119, "state": "active", "map": "aggressor", "heapBytes": 1000},
                    {"frame": 120, "state": "active", "map": "aggressor", "heapBytes": 2000},
                ],
            )
            ev = jank_hunt.unpack_bundle(
                bundle,
                dump_dir,
                {"run": 1, "map": "aggressor", "seed": 1337, "exec": "map aggressor"},
                1,
            )
            self.assertEqual(ev["classification"], "engine_work")
            self.assertEqual(ev["phase_context"], "steady_state")
            self.assertEqual(ev["dominant"], "step")
            self.assertEqual(ev["heap_growth_bytes"], 1000)
            self.assertTrue((dump_dir / "frames.jsonl").is_file())
            self.assertTrue((dump_dir / "engine.jsonl").is_file())
            self.assertTrue((dump_dir / "console.log").is_file())

    def test_cluster_separates_themes_external_load_and_one_offs(self):
        base = {
            "interval_ms": 50.0,
            "dominant": "step",
            "dump_dir": "/tmp/d",
            "exec": "map aggressor",
            "map": "aggressor",
        }
        events = [
            {**base, "run": 1, "classification": "engine_work", "phase_context": "steady_state", "signature": "engine_work|steady_state|dominant=step|read=no_read"},
            {**base, "run": 2, "classification": "engine_work", "phase_context": "steady_state", "signature": "engine_work|steady_state|dominant=step|read=no_read"},
            {**base, "run": 3, "classification": "scheduler_jitter", "phase_context": "steady_state", "signature": "scheduler_jitter|steady_state|dominant=step|read=no_read"},
            {**base, "run": 4, "classification": "storage_io", "phase_context": "load_transition", "signature": "storage_io|load_transition|dominant=step|read=handle-1"},
            {**base, "run": 5, "classification": "engine_work", "phase_context": "steady_state", "signature": "engine_work|steady_state|dominant=execute|read=no_read"},
        ]
        report = jank_hunt.cluster_events(events)
        self.assertEqual(len(report["themes"]), 1)
        self.assertEqual(report["themes"][0]["runs_affected"], 2)
        self.assertEqual(len(report["external_noise"]), 1)
        self.assertEqual(len(report["load_transitions"]), 1)
        self.assertEqual(len(report["one_offs"]), 1)
        prompt = jank_hunt.render_rca_prompt(Path("/tmp/session"), report, 20)
        self.assertIn("Recurring Steady-State Themes (1)", prompt)
        self.assertIn("External / Scheduler Jitter", prompt)
        self.assertIn("One-Off Dumps", prompt)


if __name__ == "__main__":
    unittest.main()
