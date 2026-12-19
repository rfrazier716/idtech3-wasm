#!/usr/bin/env python3
"""Unit tests for the Phase 2.3 trap signature table and generated C header."""
import json
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import gen_trap_table  # noqa: E402


class TrapSignatureTableTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.table = json.loads(gen_trap_table.TABLE_JSON.read_text())

    def test_validates_against_engine_headers_and_switches(self):
        errors = gen_trap_table.validate_against_engine(self.table)
        self.assertEqual(errors, [], "\n".join(errors))

    def test_generated_c_header_in_sync(self):
        expected = gen_trap_table.generate_header(self.table)
        actual = gen_trap_table.OUT_HEADER.read_text()
        self.assertEqual(actual, expected)

    def test_all_three_modules_covered(self):
        mods = self.table["modules"]
        self.assertEqual(set(mods.keys()), {"game", "cgame", "ui"})
        self.assertEqual(len(mods["game"]["traps"]), 195)
        self.assertEqual(len(mods["cgame"]["traps"]), 99)
        self.assertEqual(len(mods["ui"]["traps"]), 96)

    def test_explicit_exceptions_documented(self):
        by_name = {
            t["name"]: t
            for m in self.table["modules"].values()
            for t in m["traps"]
        }
        required_exceptions = {
            "G_LOCATE_GAME_DATA": "shared_memory_registration",
            "G_LINKENTITY": "entity_linking",
            "G_UNLINKENTITY": "entity_linking",
            "G_SET_BRUSH_MODEL": "entity_linking",
            "G_BOT_ALLOCATE_CLIENT": "bot_client_alloc_entity_write",
            "G_BOT_FREE_CLIENT": "bot_client_free_entity_write",
            "BOTLIB_USER_COMMAND": "reentrant_vm_call",
            "CG_UPDATESCREEN": "reentrant_vm_call",
            "UI_UPDATESCREEN": "reentrant_vm_call",
            "G_ERROR": "non_returning_longjmp",
            "CG_ERROR": "non_returning_longjmp",
            "UI_ERROR": "non_returning_longjmp",
        }
        for name, expected_kind in required_exceptions.items():
            self.assertIn(name, by_name)
            self.assertIn("exception", by_name[name], f"{name} missing exception")
            self.assertEqual(by_name[name]["exception"]["kind"], expected_kind)
            self.assertTrue(by_name[name]["exception"].get("detail"))

    def test_only_five_canonical_arg_kinds(self):
        allowed = {"i32", "f32", "string", "in_buf", "out_buf"}
        for mod_name, mod in self.table["modules"].items():
            for t in mod["traps"]:
                for arg in t["args"]:
                    self.assertIn(
                        arg["kind"], allowed, f"{mod_name}.{t['name']}.{arg['name']}"
                    )


if __name__ == "__main__":
    unittest.main(verbosity=2)
