#!/usr/bin/env python3
"""Unit tests for the trap signature table and generated artifacts.

Negative tests mutate a copy of the table and prove the validators
catch a wrong trap number, a wrong C type, and a wrong guest symbol:
the check tightens, it never loosens.
"""
import copy
import json
import os
import shutil
import subprocess
import sys
import tempfile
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

    def test_schema2_fields_present(self):
        self.assertEqual(self.table["schema_version"], 2)
        for mod in self.table["modules"].values():
            for t in mod["traps"]:
                self.assertTrue(t["symbol"], t["name"])
                self.assertEqual(len(t["c_params"]), len(t["args"]), t["name"])

    def test_all_layers_validate(self):
        errors = gen_trap_table.validate_all(self.table)
        self.assertEqual(errors, [], "\n".join(errors))

    def test_generated_outputs_in_sync(self):
        for path, expected in gen_trap_table.generated_outputs(self.table).items():
            self.assertTrue(path.exists(), f"missing {path}")
            self.assertEqual(path.read_text(), expected, str(path))

    def test_known_divergences_ledgered(self):
        ids = {d["id"] for d in self.table["known_divergences"]}
        self.assertTrue({
            "cgame-testprint", "game-matrix-angle-asm",
            "cm-loadmodel-unhandled",
        } <= ids)

    def test_negative_wrong_trap_number_caught(self):
        bad = copy.deepcopy(self.table)
        bad["modules"]["game"]["traps"][0]["id"] = 999
        errors = gen_trap_table.validate_all(bad)
        self.assertTrue(any("G_PRINT" in e for e in errors), errors)

    def test_negative_wrong_c_type_caught(self):
        bad = copy.deepcopy(self.table)
        trap = bad["modules"]["game"]["traps"][0]
        trap["c_params"] = ["int"]
        errors = gen_trap_table.validate_all(bad)
        self.assertTrue(any("G_PRINT" in e for e in errors), errors)

    def test_negative_wrong_symbol_caught(self):
        bad = copy.deepcopy(self.table)
        bad["modules"]["cgame"]["traps"][0]["symbol"] = "trap_Wrong"
        errors = gen_trap_table.validate_all(bad)
        self.assertTrue(any("trap_Wrong" in e or "CG_PRINT" in e
                            for e in errors), errors)

    def test_rust_bindings_compile(self):
        rustc = shutil.which("rustc") or str(
            Path.home() / ".cargo" / "bin" / "rustc")
        if not Path(rustc).exists():
            self.skipTest("rustc not available")
        with tempfile.TemporaryDirectory() as tmp:
            for mod in ("game", "cgame", "ui"):
                src = gen_trap_table.GENERATED_DIR / f"{mod}_traps.rs"
                result = subprocess.run(
                    [rustc, "--edition", "2021", "--crate-type", "lib",
                     "--emit=metadata", "-o", os.path.join(tmp, f"{mod}.rmeta"),
                     str(src)],
                    capture_output=True, text=True)
                self.assertEqual(result.returncode, 0,
                                 f"{mod}: {result.stderr}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
