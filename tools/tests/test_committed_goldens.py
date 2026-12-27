"""Committed check goldens must match the corpus lock.

The lifecycle investigation (2026-12-27) found the committed
golden-lifecycle.json was still the pre-v4 file while goldens.lock
pinned the v4 payload: the stale file read as a 60-tick transition
shift that never happened. Where a check keeps a committed copy of a
locked golden, its hash must equal the lock, so a corpus re-record
that forgets to sync the copy fails here instead of masquerading as
a behavior change.
"""
import hashlib
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# (session, locked file) -> committed copy in the check directory.
COMMITTED = {
    ("ffa", "golden.json"): "harness/checks/bot-match/golden.json",
    ("ffa-shouse", "golden-shouse.json"):
        "harness/checks/bot-match-maps/golden-shouse.json",
    ("ctf", "golden-ctf.json"): "harness/checks/ctf-match/golden-ctf.json",
    ("lifecycle", "golden-lifecycle.json"):
        "harness/checks/server-lifecycle/golden-lifecycle.json",
    ("lifecycle", "golden-tick30.json"):
        "harness/checks/server-lifecycle/golden-tick30.json",
    ("scenes", "golden.json"): "harness/checks/renderer-scenes/golden.json",
}


class CommittedGoldensMatchLock(unittest.TestCase):
    def test_committed_copies_hash_to_lock(self):
        lock = json.loads(
            (ROOT / "harness/corpus/goldens.lock").read_text())
        for (session, name), rel in sorted(COMMITTED.items()):
            with self.subTest(session=session, file=name):
                want = lock["sessions"][session][name]
                got = hashlib.sha256((ROOT / rel).read_bytes()).hexdigest()
                self.assertEqual(
                    got, want,
                    f"{rel} is stale against goldens.lock "
                    f"({session}/{name}); sync it to the locked payload "
                    f"or re-record the corpus")


if __name__ == "__main__":
    unittest.main()
