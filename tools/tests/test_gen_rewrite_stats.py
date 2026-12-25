"""Rewrite-stats generation with more than one feature group.

  python3 -m unittest discover tools/tests -v

The PC parser flip (feature "rust-pc") joined cbot as a second
feature-seam group: a build may carry either, both, or neither, and
every combination must number its seams densely from zero with the
Rust table and the C name table agreeing.
"""
import importlib.util
import pathlib
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "gen_rewrite_stats", ROOT / "tools/gen-rewrite-stats.py")
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)

ENTRIES = [
    ("idt3_rs_always_a", None),
    ("idt3_rs_always_b", None),
    ("idt3_rs_pc_one", "rust-pc"),
    ("idt3_rs_pc_two", "rust-pc"),
    ("idt3_rs_cbot_one", "cbot"),
]
STATS = ("// BEGIN GENERATED SEAM TABLE\nold\n"
         "// END GENERATED SEAM TABLE\n")


def seams_toml(entries):
    lines = []
    for symbol, feature in entries:
        lines += ["[[seam]]", f'symbol = "{symbol}"', 'kind = "seam"']
        if feature:
            lines.append(f'feature = "{feature}"')
        lines += ['direction = "c-to-rust"', 'callers = ["x.c"]',
                  "pointers = []", 'removed_by = "8.2 Bots"', ""]
    return "\n".join(lines)


class MultiFeature(unittest.TestCase):
    def test_table_indices_dense_per_combination(self):
        table = gen.table_text(ENTRIES, STATS)
        # Always-present seams keep their indices in every build.
        self.assertIn("IDT3_RS_ALWAYS_A: usize = 0;", table)
        self.assertIn("IDT3_RS_ALWAYS_B: usize = 1;", table)
        # First feature group starts right after them.
        self.assertIn('#[cfg(feature = "rust-pc")]', table)
        self.assertIn("IDT3_RS_PC_ONE: usize = 2 + 0;", table)
        self.assertIn("IDT3_RS_PC_TWO: usize = 2 + 1;", table)
        # Second group shifts by the first group's size only when
        # that feature is on, so cbot-only builds stay dense.
        self.assertIn(
            'IDT3_RS_CBOT_ONE: usize =\n        2 + if cfg!(feature = '
            '"rust-pc") { 2 } else { 0 } + 0;', table)
        self.assertIn(
            "SEAM_COUNT: usize = 2\n"
            '    + if cfg!(feature = "rust-pc") { 2 } else { 0 }\n'
            '    + if cfg!(feature = "cbot") { 1 } else { 0 };', table)

    def test_header_count_and_names_agree(self):
        header = gen.header_text(ENTRIES)
        self.assertIn("#ifdef IDT3_RUST_PC\n#define IDT3_RUST_PC_SEAMS 2\n"
                      "#else\n#define IDT3_RUST_PC_SEAMS 0\n#endif", header)
        self.assertIn("#ifdef IDT3_CBOT\n#define IDT3_CBOT_SEAMS 1\n"
                      "#else\n#define IDT3_CBOT_SEAMS 0\n#endif", header)
        self.assertIn("#define REWRITE_SEAM_COUNT "
                      "(2 + IDT3_RUST_PC_SEAMS + IDT3_CBOT_SEAMS)", header)
        # Name order matches index order: always, rust-pc, cbot.
        self.assertLess(header.index("idt3_rs_always_b"),
                        header.index("#ifdef IDT3_RUST_PC\n\t\"idt3_rs_pc_one\""))
        self.assertLess(header.index("idt3_rs_pc_two"),
                        header.index("#ifdef IDT3_CBOT\n\t\"idt3_rs_cbot_one\""))

    def test_single_feature_still_generates(self):
        entries = [("idt3_rs_a", None), ("idt3_rs_cbot_one", "cbot")]
        table = gen.table_text(entries, STATS)
        self.assertIn("IDT3_RS_CBOT_ONE: usize = 1 + 0;", table)
        self.assertIn('SEAM_COUNT: usize = 1 + if cfg!(feature = "cbot") '
                      "{ 1 } else { 0 };", table)

    def test_no_feature_still_generates(self):
        entries = [("idt3_rs_a", None)]
        self.assertIn("SEAM_COUNT: usize = 1;",
                      gen.table_text(entries, STATS))
        self.assertIn("#define REWRITE_SEAM_COUNT 1",
                      gen.header_text(entries))

    def rejected(self, entries, message):
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            (root / "binder").mkdir()
            (root / "binder/seams.toml").write_text(seams_toml(entries))
            with self.assertRaises(SystemExit) as caught:
                gen.seams(root)
            self.assertIn(message, str(caught.exception))

    def test_always_present_after_feature_rejected(self):
        self.rejected([("idt3_rs_pc_one", "rust-pc"),
                       ("idt3_rs_a", None)],
                      "always-present seam after a feature seam")

    def test_interleaved_feature_groups_rejected(self):
        self.rejected([("idt3_rs_pc_one", "rust-pc"),
                       ("idt3_rs_cbot_one", "cbot"),
                       ("idt3_rs_pc_two", "rust-pc")],
                      "feature 'rust-pc' seams are not grouped")


if __name__ == "__main__":
    unittest.main()
