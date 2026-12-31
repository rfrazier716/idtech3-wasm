"""tools/check-legacy-symbols.py: a legacy-off link carries none of
the client legacy set (deletability leg b, #127). Seeded faults: a
trap body symbol, an adapter module path, a legacy-only string, and a
positive control that must see them. The real-build run (a re-ungated
`RetainedServices::cgame_trap` caught in a push-cube link) is in the
#127 fix record; CI runs the check on both legacy-off builds."""
import contextlib
import importlib.util
import io
import shutil
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "legacy_symbols", ROOT / "tools/check-legacy-symbols.py")
ls = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ls)

HEADER = "    Addr      Off     Size Out     In      Symbol\n"
CLEAN_MAP = HEADER + (
    "       -    ae1ae      706                 "
    "_RNvMNtNtCs3dFwENhRd7y_6engine6server4hostNtB2_10ServerHost"
    "21send_client_gamestate\n"
    "       -    73a90      222                 "
    "_RNvXNtCsbE1ttA4gOlU_8host_web6guests16classify_ui_trap\n")
CLEAN_WASM = b"\0asm\x01\0\0\0 vm/cgame.qvm vm/ui.qvm CM_LoadMap"

LEGACY_MAP = HEADER + "".join(
    f"       -    1000      10                 _RNvXs_{len(n)}{n}\n"
    for n in ls.FUNCTIONS if n not in ls.INLINABLE) + (
    "       -    1000      10                 "
    "_RNvNtCsabc_7runtime11client_game5cgame\n"
    "       -    1000      10                 "
    "_RNvNtCsabc_7runtime6qagame8dispatch\n"
    "       -    1000      10                 "
    "_RNvNtCsabc_7runtime12vm_lifecycle4load\n"
    "       -    1000      10                 "
    "_RNvNtCsQ1w2_3qvm6module4load\n")
LEGACY_WASM = CLEAN_WASM + b"".join(ls.STRINGS)


class LegacySymbols(unittest.TestCase):
    def setUp(self):
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir)

    def run_check(self, map_text, wasm, *extra):
        (self.dir / "host.map").write_text(map_text)
        (self.dir / "host.wasm").write_bytes(wasm)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ls.main(["--map", str(self.dir / "host.map"),
                            "--wasm", str(self.dir / "host.wasm"), *extra])
        return code, out.getvalue()

    def test_clean_link_passes_despite_lookalike_names(self):
        # send_client_gamestate, classify_ui_trap and the pure
        # checksum pak names are core, not the legacy set.
        code, out = self.run_check(CLEAN_MAP, CLEAN_WASM)
        self.assertEqual(code, 0, out)

    def test_seeded_trap_body_symbol_fails(self):
        code, out = self.run_check(
            CLEAN_MAP + "  - 1 1  _RNvXs_NtCsx_6engine10cgame_trap\n",
            CLEAN_WASM)
        self.assertEqual(code, 1, out)
        self.assertIn("fn cgame_trap", out)

    def test_seeded_adapter_module_fails(self):
        code, out = self.run_check(
            CLEAN_MAP + "  - 1 1  _RNvNtCsabc_7runtime11client_game2ui4call\n",
            CLEAN_WASM)
        self.assertEqual(code, 1, out)
        self.assertIn("module runtime::client_game", out)

    def test_seeded_legacy_string_fails(self):
        code, out = self.run_check(
            CLEAN_MAP, CLEAN_WASM + b"Bad UI system trap: %d")
        self.assertEqual(code, 1, out)
        self.assertIn("string 'Bad UI system trap'", out)

    def test_positive_control_sees_every_marker(self):
        code, out = self.run_check(LEGACY_MAP, LEGACY_WASM,
                                   "--expect", "present")
        self.assertEqual(code, 0, out)
        code, out = self.run_check(LEGACY_MAP, LEGACY_WASM)
        self.assertEqual(code, 1, out)

    def test_positive_control_fails_when_a_marker_is_missing(self):
        code, out = self.run_check(
            LEGACY_MAP.replace("7ui_trap", "7xx_xxxx"), LEGACY_WASM,
            "--expect", "present")
        self.assertEqual(code, 1, out)
        self.assertIn("fn ui_trap", out)

    def test_not_a_map_or_missing_files_fail(self):
        code, out = self.run_check("garbage\n", CLEAN_WASM)
        self.assertEqual(code, 1, out)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = ls.main(["--map", str(self.dir / "none.map"),
                            "--wasm", str(self.dir / "none.wasm")])
        self.assertEqual(code, 1)


if __name__ == "__main__":
    unittest.main()
