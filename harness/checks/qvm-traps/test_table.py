#!/usr/bin/env python3
"""Unit tests for the trap signature table and generated artifacts.

Negative tests mutate a copy of the table and prove the validators
catch a wrong trap number, a wrong C type, and a wrong guest symbol:
the check tightens, it never loosens. Shared type tests do the same
for a wrong registered size or key offset, and compile the generated
C layout assertions against the real engine headers.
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



class SharedTypesTests(unittest.TestCase):
    # The M4 core set with pinned sizes, plus the two nested
    # dependencies generated ahead of them.
    CORE_SIZES = {
        "entityState_t": 208,
        "playerState_t": 468,
        "sharedEntity_t": 516,
        "entityShared_t": 308,
        "usercmd_t": 24,
        "trace_t": 56,
        "snapshot_t": 53772,
        "vmCvar_t": 272,
        "glconfig_t": 11332,
        "gameState_t": 20100,
        "refEntity_t": 140,
        "refdef_t": 368,
        "pc_token_t": 1040,
    }

    @classmethod
    def setUpClass(cls):
        cls.table = json.loads(gen_trap_table.TABLE_JSON.read_text())
        cls.layouts, cls.layout_errors = \
            gen_trap_table.shared_type_layouts(cls.table)

    def test_core_set_registered_full_coverage(self):
        registry = {t["c_name"]: t
                    for t in self.table["shared_types"]["types"]}
        for c_name, size in self.CORE_SIZES.items():
            self.assertIn(c_name, registry)
            self.assertEqual(registry[c_name]["size"], size, c_name)
            self.assertEqual(registry[c_name]["coverage"], "full", c_name)
        for dep in ("trajectory_t", "cplane_t"):
            self.assertIn(dep, registry)
            self.assertTrue(registry[dep].get("dependency"), dep)

    def test_harvested_layouts_match_registry(self):
        self.assertEqual(self.layout_errors, [])
        errors = gen_trap_table.validate_shared_types(self.table)
        self.assertEqual(errors, [], "\n".join(errors))
        for c_name, size in self.CORE_SIZES.items():
            self.assertEqual(self.layouts[c_name]["size"], size, c_name)
            self.assertEqual(self.layouts[c_name]["align"], 4, c_name)

    def test_array_dimensions_harvested_from_defines(self):
        def dims(c_name, field_name):
            for field in self.layouts[c_name]["fields"]:
                if field["c_name"] == field_name:
                    return field["dims"]
            self.fail(f"{c_name}.{field_name} not harvested")
        self.assertEqual(dims("snapshot_t", "entities"), [256])
        self.assertEqual(dims("snapshot_t", "areamask"), [32])
        self.assertEqual(dims("gameState_t", "stringOffsets"), [1024])
        self.assertEqual(dims("gameState_t", "stringData"), [16000])
        self.assertEqual(dims("glconfig_t", "extensions_string"), [8192])
        self.assertEqual(dims("refdef_t", "text"), [8, 32])
        self.assertEqual(dims("playerState_t", "stats"), [16])
        self.assertEqual(dims("pc_token_t", "string"), [1024])

    def test_rust_field_names(self):
        cases = {
            "ownerNum": "owner_num",
            "eType": "e_type",
            "svFlags": "sv_flags",
            "shaderRGBA": "shader_rgba",
            "otherEntityNum2": "other_entity_num2",
            "delta_angles": "delta_angles",
            "type": "type_",
        }
        for c_name, rust_name in cases.items():
            self.assertEqual(gen_trap_table.rust_field_name(c_name),
                             rust_name, c_name)

    def test_negative_wrong_registered_size_caught(self):
        bad = copy.deepcopy(self.table)
        for entry in bad["shared_types"]["types"]:
            if entry["c_name"] == "entityState_t":
                entry["size"] = 209
        errors = gen_trap_table.validate_all(bad)
        self.assertTrue(
            any("entityState_t" in e and "size" in e for e in errors),
            errors)

    def test_negative_wrong_key_offset_caught(self):
        bad = copy.deepcopy(self.table)
        for entry in bad["shared_types"]["types"]:
            if entry["c_name"] == "snapshot_t":
                entry["key_offsets"]["entities"] = 512
        errors = gen_trap_table.validate_shared_types(bad)
        self.assertTrue(
            any("snapshot_t.entities" in e and "offset" in e
                for e in errors), errors)

    def test_negative_opaque_coverage_rejected(self):
        bad = copy.deepcopy(self.table)
        bad["shared_types"]["types"][0]["coverage"] = "opaque"
        errors = gen_trap_table.validate_shared_types(bad)
        self.assertTrue(any("coverage" in e for e in errors), errors)

    def _cc(self):
        cc = shutil.which("cc")
        if not cc:
            self.skipTest("host cc not available")
        return cc

    def test_c_layout_assertions_compile_against_real_headers(self):
        cc = self._cc()
        root = gen_trap_table.ROOT
        with tempfile.TemporaryDirectory() as tmp:
            exe = os.path.join(tmp, "shared_types_assert")
            result = subprocess.run(
                [cc, "-std=c11", "-Wall", "-Wextra",
                 f"-I{root / 'engine/code'}",
                 f"-I{gen_trap_table.GENERATED_DIR}",
                 str(gen_trap_table.GENERATED_DIR
                     / "shared_types_assert.c"),
                 "-o", exe],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            run = subprocess.run([exe], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)

    def test_negative_wrong_c_offset_assertion_caught(self):
        cc = self._cc()
        root = gen_trap_table.ROOT
        header = (gen_trap_table.GENERATED_DIR
                  / "shared_types.h").read_text()
        needle = "offsetof(qvm_entityState_t, solid) == 176"
        self.assertIn(needle, header)
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "shared_types.h").write_text(
                header.replace(needle,
                               "offsetof(qvm_entityState_t, solid) == 177"))
            shutil.copy(gen_trap_table.GENERATED_DIR
                        / "shared_types_assert.c", tmp)
            result = subprocess.run(
                [cc, "-std=c11", f"-I{root / 'engine/code'}", f"-I{tmp}",
                 os.path.join(tmp, "shared_types_assert.c"),
                 "-o", os.path.join(tmp, "assert")],
                capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0,
                                "mutated offset assertion compiled")

    def test_rust_shared_types_compile(self):
        rustc = shutil.which("rustc") or str(
            Path.home() / ".cargo" / "bin" / "rustc")
        if not Path(rustc).exists():
            self.skipTest("rustc not available")
        src = gen_trap_table.GENERATED_DIR / "shared_types.rs"
        with tempfile.TemporaryDirectory() as tmp:
            result = subprocess.run(
                [rustc, "--edition", "2021", "--crate-type", "lib",
                 "--emit=metadata", "-o", os.path.join(tmp, "st.rmeta"),
                 str(src)],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            # Negative: a wrong size assertion must not compile.
            mutated = Path(tmp, "shared_types.rs")
            needle = "size_of::<EntityState>() == 208"
            self.assertIn(needle, src.read_text())
            mutated.write_text(src.read_text().replace(
                needle, "size_of::<EntityState>() == 209"))
            result = subprocess.run(
                [rustc, "--edition", "2021", "--crate-type", "lib",
                 "--emit=metadata", "-o", os.path.join(tmp, "bad.rmeta"),
                 str(mutated)],
                capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0,
                                "mutated size assertion compiled")

if __name__ == "__main__":
    unittest.main(verbosity=2)
