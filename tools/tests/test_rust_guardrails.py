"""Every guardrail must reject a deliberate violation and accept the real tree.

  python3 -m unittest discover tools/tests -v

Violations are seeded into a small repository in a temporary directory, so
that the tests do not depend on how far the rewrite is; only the policy in
rust/guardrails.toml is the real one. Needs cargo and the pinned toolchain.
Artifact checks run on synthetic Wasm, linker maps and nm output. RealTree
checks this repository. RealProduct and RealArtifacts seed violations against
the real product and harness builds and are skipped without them.
"""
import contextlib
import importlib.util
import io
import json
import shutil
import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "guardrails", ROOT / "tools/check-rust-guardrails.py")
g = importlib.util.module_from_spec(spec)
spec.loader.exec_module(g)

PROBE = "idt3_rs_link_probe"
SYSTEM = "#![no_std]\n#![forbid(unsafe_code)]\n"
SEAM = f"""
[[seam]]
symbol = "{PROBE}"
kind = "seam"
direction = "c-to-rust"
callers = ["common.c"]
pointers = []
removed_by = "4.1"
"""
LOCK = 'version = 4\n\n[[package]]\nname = "idt3-abi"\nversion = "0.0.0"\n' \
       '\n[[package]]\nname = "{}"\nversion = "0.0.0"\n' \
       'dependencies = [\n "idt3-abi",\n]\n'
PACKAGE = '[package]\nname = "{}"\nversion = "0.0.0"\nedition = "2024"\n'
FILES = {
    ".gitignore": "target/\n",
    "rust/Cargo.toml": '[workspace]\nresolver = "3"\nmembers = ["abi", "qvm"]\n',
    "rust/Cargo.lock": LOCK.format("idt3-qvm"),
    "rust/DEPENDENCIES.md": "| Crate | Version |\n|---|---|\n",
    "rust/host-imports-target.txt": "# target\nlog.write\nclock.now_ms\n",
    "rust/host-web/src/gl_imports.rs": "",
    "rust/abi/Cargo.toml": PACKAGE.format("idt3-abi"),
    "rust/abi/src/lib.rs": SYSTEM,
    "rust/qvm/Cargo.toml": PACKAGE.format("idt3-qvm")
        + '[dependencies]\nabi = { package = "idt3-abi", path = "../abi" }\n',
    "rust/qvm/src/lib.rs": SYSTEM + "mod opcode;\n",
    "rust/qvm/src/opcode.rs": "",
    "binder/Cargo.toml": PACKAGE.format("idt3-binder")
        + '[dependencies]\nidt3-abi = { path = "../rust/abi" }\n',
    "binder/Cargo.lock": LOCK.format("idt3-binder"),
    "binder/src/lib.rs":
        '#[unsafe(no_mangle)]\npub extern "C" fn probe() {}\n',
    "binder/seams.toml": SEAM,
    "binder/retired.toml": "",
    "harness/checks/qvm-opcodes/check.json":
        '{"commands": [["{python}", "check.py", "--negative-test"]]}',
    "harness/checks/qvm-opcodes/check.py": '"--negative-test"',
    "harness/checks/qvm-opcodes/README.md": "Negative test: a stub fails.",
}


class Fixture(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for file, text in FILES.items():
            self.write(file, text)
        self.copy("rust/guardrails.toml")
        # Policy paths check: every listed crate directory exists in
        # the fixture, as in the real tree; contents stay minimal.
        import tomllib
        policy = tomllib.loads((self.root / "rust/guardrails.toml").read_text())
        for crate in policy["crate"].values():
            (self.root / crate["path"]).mkdir(parents=True, exist_ok=True)
        # Shim policy paths create harness/checks/<name>/ dirs; seed
        # the teeth files so checks-have-teeth sees complete checks.
        for check in (self.root / "harness/checks").iterdir():
            if not (check / "check.json").exists():
                self.write(f"harness/checks/{check.name}/check.json",
                           '{"commands": [["{python}", "check.py",'
                           ' "--negative-test"]]}')
                self.write(f"harness/checks/{check.name}/check.py",
                           '"--negative-test"')
                self.write(f"harness/checks/{check.name}/README.md",
                           "Negative test: a stub fails.")
        self.copy("binder/rust-toolchain.toml")
        self.copy("rust/rust-toolchain.toml")
        subprocess.run(["git", "init", "-q", self.root], check=True)

    def copy(self, file):
        self.write(file, (ROOT / file).read_text())

    def write(self, file, text):
        path = self.root / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def append(self, file, text):
        self.write(file, (self.root / file).read_text() + text)

    def replace(self, file, old, new):
        text = (self.root / file).read_text()
        self.assertIn(old, text)
        self.write(file, text.replace(old, new))

    def add_crate(self, name, deps="", lib=SYSTEM, directory=None):
        """Create a workspace member and update the lock file."""
        directory = directory or name
        self.write(f"rust/{directory}/Cargo.toml",
                   f'[package]\nname = "idt3-{name}"\nversion = "0.0.0"\n'
                   f'edition = "2024"\n{deps}')
        self.write(f"rust/{directory}/src/lib.rs", lib)
        self.replace("rust/Cargo.toml", '"qvm"', f'"qvm", "{directory}"')

    def lock(self):
        r = g.cargo(["update", "--workspace", "--offline"], self.root / "rust")
        self.assertEqual(r.returncode, 0, r.stderr)

    def errors(self, check, *args, **kw):
        try:
            return "\n".join(check(g.Repo(self.root), *args, **kw)[0])
        except g.CheckError as e:
            return str(e)

    def ok(self, check, *args, **kw):
        self.assertEqual(self.errors(check, *args, **kw), "")

    def rejected(self, pattern, check, *args, **kw):
        self.assertRegex(self.errors(check, *args, **kw), pattern)


class RealTree(unittest.TestCase):
    def test_source_checks(self):
        repo = g.Repo(ROOT)
        for check in (g.check_policy_paths, g.check_dependency_direction, g.check_no_std, g.check_forbid_unsafe,
                      g.check_sdk_tiers, g.check_no_globals, g.check_ffi_in_place,
                      g.check_deterministic_float, g.check_dependencies_approved,
                      g.check_no_banned_crates,
                      g.check_checks_have_teeth, g.check_manifests,
                      g.check_target_imports, g.check_cbot_default_off):
            with self.subTest(check.__name__):
                self.assertEqual(check(repo)[0], [])


class Lexer(unittest.TestCase):
    def words(self, text):
        return [t[1] for t in g.lex(text) if t[0] == "ident"]

    def test_comments_strings_and_lifetimes_hide_keywords(self):
        self.assertEqual(self.words(
            '// static\n/* /* static */ static */ "static \\" static" r#"" static"#\n'
            "b\"static\" 's' '\\'' '\\u{73}' &'static r#static a"), ["r#static", "a"])

    def test_lines(self):
        self.assertEqual(g.lex("/*\n\n*/\nx")[0], ("ident", "x", 4))

    def test_unterminated(self):
        for text in ("/* /* */", 'r#"abc"'):
            with self.assertRaises(g.CheckError):
                g.lex(text)


class PolicyPaths(Fixture):
    CHECK = staticmethod(g.check_policy_paths)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_stale_entry_rejected(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.ghost]\npath = "tools/ghost"\ndeps = []\n')
        self.rejected("crate.ghost: policy path tools/ghost does not exist",
                      self.CHECK)

    def test_unlisted_dependency_rejected(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.ghost]\npath = "rust/abi"\n'
                    'deps = ["nosuch"]\n')
        self.rejected("crate.ghost: dependency nosuch is not a listed crate",
                      self.CHECK)


class DependencyDirection(Fixture):
    CHECK = staticmethod(g.check_dependency_direction)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_allowed_system_edge(self):
        self.add_crate("collision")
        self.add_crate("server", '[dependencies]\nidt3-collision = { path = "../collision" }\n')
        self.lock()
        self.ok(self.CHECK)

    def test_system_to_system(self):
        self.add_crate("vfs")
        self.add_crate("collision", '[dependencies]\nidt3-vfs = { path = "../vfs" }\n')
        self.lock()
        self.rejected("collision -> vfs is not an allowed edge", self.CHECK)

    def test_renamed_dev_and_target_dependencies(self):
        for table in ("dependencies", "dev-dependencies", "build-dependencies",
                      "target.'cfg(unix)'.dependencies"):
            with self.subTest(table):
                self.setUp()
                self.add_crate("vfs")
                self.add_crate("netcode", f'[{table}]\nabi = {{ package = "idt3-vfs", '
                               'path = "../vfs", optional = false }\n')
                self.lock()
                self.rejected("netcode -> vfs", self.CHECK)

    def test_unplanned_crate(self):
        self.add_crate("util")
        self.lock()
        self.rejected("rust/util: crate is not listed", self.CHECK)

    def test_name_of_an_exempt_crate_does_not_help(self):
        self.add_crate("host-web", directory="util")
        self.lock()
        self.rejected("rust/util: crate is not listed", self.CHECK)

    def test_crate_outside_the_workspace(self):
        self.write("tools/util/Cargo.toml", '[package]\nname = "util"\n[workspace]\n')
        self.write("tools/util/src/lib.rs", "")
        self.write("tools/util/Cargo.lock",
                   'version = 4\n[[package]]\nname = "util"\nversion = "0.0.0"\n')
        self.rejected("tools/util: crate is not listed", self.CHECK)

    def test_stale_lock_file(self):
        self.add_crate("vfs")
        self.rejected("cargo metadata", self.CHECK)


class SdkTiers(Fixture):
    CHECK = staticmethod(g.check_sdk_tiers)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def seed(self, old, new):
        self.replace("rust/guardrails.toml", old, new)

    def test_tier0_cannot_depend_on_engine(self):
        self.seed('[crate.math]\npath = "rust/math"\ndeps = []',
                  '[crate.math]\npath = "rust/math"\ndeps = ["runtime"]')
        self.rejected("math -> runtime: Tier 0", self.CHECK)

    def test_module_apis_cannot_name_each_other(self):
        self.seed('deps = ["abi", "math", "sdk-types"]\ntier = 0\nmodule = "game"',
                  'deps = ["abi", "math", "sdk-types", "cgame-api"]\n'
                  'tier = 0\nmodule = "game"')
        self.rejected("Tier 0 crate game-api depends on module API "
                      "cgame-api", self.CHECK)
        # A non-module Tier 0 crate naming a module API is the
        # smuggling path: sdk-types -> game-api would let the
        # cgame API reach the game API through sdk-types.
        self.setUp()
        self.seed('[crate.sdk-types]\npath = "rust/sdk-types"\n'
                  'deps = ["abi"]',
                  '[crate.sdk-types]\npath = "rust/sdk-types"\n'
                  'deps = ["abi", "game-api"]')
        self.rejected("Tier 0 crate sdk-types depends on module API "
                      "game-api", self.CHECK)

    def test_game_cannot_name_cgame_or_engine(self):
        # A Tier 1 game crate wired to the cgame API, then to an
        # engine crate: both edges reject, in separate fixtures.
        self.append("rust/guardrails.toml",
                    '\n[crate.pushcube-game]\npath = "rust/pushcube-game"\n'
                    'deps = ["game-api", "cgame-api"]\ntier = 1\n'
                    'module = "game"\n')
        self.rejected("pushcube-game -> cgame-api: Tier 1 game crate "
                      "depends on the cgame API", self.CHECK)
        self.setUp()
        self.append("rust/guardrails.toml",
                    '\n[crate.pushcube-game]\npath = "rust/pushcube-game"\n'
                    'deps = ["game-api", "server"]\ntier = 1\n'
                    'module = "game"\n')
        self.rejected("pushcube-game -> server: Tier 1 game crate "
                      "depends on Tier 2", self.CHECK)

    def test_shared_crate_sees_no_module_api(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.pushcube-shared]\n'
                    'path = "rust/pushcube-shared"\n'
                    'deps = ["sdk-types", "math", "game-api"]\ntier = 1\n'
                    'module = "shared"\n')
        self.rejected("pushcube-shared -> game-api: Tier 1 shared crate",
                      self.CHECK)

    def test_engine_cannot_depend_on_game(self):
        self.seed('[crate.runtime]\npath = "rust/runtime"\ndeps = [',
                  '[crate.runtime]\npath = "rust/runtime"\n'
                  'deps = ["guest-pushcube-game", ')
        self.rejected("runtime -> guest-pushcube-game: Tier 2", self.CHECK)

    def test_sdk_crates_take_no_exemptions(self):
        self.seed('[crate.game-api]\npath = "rust/game-api"\n'
                  'deps = ["abi", "math", "sdk-types"]\ntier = 0',
                  '[crate.game-api]\npath = "rust/game-api"\n'
                  'deps = ["abi", "math", "sdk-types"]\ntier = 0\n'
                  'unsafe = true')
        self.rejected("crate.game-api: Tier 0 SDK crate may not take "
                      "the unsafe exemption", self.CHECK)
        self.setUp()
        self.append("rust/guardrails.toml",
                    '\n[crate.pushcube-ui]\npath = "rust/pushcube-ui"\n'
                    'deps = ["ui-api"]\ntier = 1\nmodule = "ui"\n'
                    'std = true\n')
        self.rejected("crate.pushcube-ui: Tier 1 SDK crate may not take "
                      "the std exemption", self.CHECK)

    def test_legacy_guest_only_under_guest(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.fake-legacy]\npath = "rust/fake-legacy"\n'
                    'deps = []\ntier = 1\nmodule = "game"\n'
                    'legacy_guest = true\nunsafe = true\n')
        self.rejected("crate.fake-legacy: legacy_guest is only for "
                      "Tier 1 crates under guest/", self.CHECK)

    def test_every_crate_carries_a_tier(self):
        self.seed('[crate.qvm]\npath = "rust/qvm"\ndeps = ["abi"]\ntier = 2',
                  '[crate.qvm]\npath = "rust/qvm"\ndeps = ["abi"]')
        self.rejected("crate.qvm: tier must be", self.CHECK)

    def test_app_crate_wires_lower_tiers_only(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.pushcube-web]\npath = "apps/pushcube-web"\n'
                    'deps = ["runtime", "guest-pushcube-game"]\ntier = 3\n'
                    '\n[crate.other-web]\npath = "apps/other-web"\n'
                    'deps = ["pushcube-web"]\ntier = 3\n')
        self.rejected("other-web -> pushcube-web: Tier 3", self.CHECK)


class NoStd(Fixture):
    CHECK = staticmethod(g.check_no_std)

    def test_unmodified_builds(self):
        self.ok(self.CHECK)

    def test_missing_or_conditional_attribute(self):
        for attr in ("", "// #![no_std]\n", "#![cfg_attr(not(test), no_std)]\n"):
            with self.subTest(attr):
                self.write("rust/qvm/src/lib.rs", attr)
                self.rejected(r"qvm/src/lib.rs: needs an unconditional #!\[no_std\]",
                              self.CHECK, build=False)

    def test_extern_crate_std(self):
        self.write("rust/qvm/src/opcode.rs", "extern crate std;\n")
        self.rejected("opcode.rs:1: extern crate std", self.CHECK, build=False)

    def test_clock_does_not_build(self):
        self.append("rust/qvm/src/lib.rs",
                    "pub fn now() -> std::time::Instant { std::time::Instant::now() }\n")
        self.rejected("idt3-qvm does not build for wasm32-unknown-unknown", self.CHECK)

    def test_exempt_crate_may_use_std(self):
        self.add_crate("runtime", lib="")
        self.lock()
        self.ok(self.CHECK, build=False)


class ForbidUnsafe(Fixture):
    CHECK = staticmethod(g.check_forbid_unsafe)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_missing_weaker_or_conditional(self):
        for attr in ("", "#![deny(unsafe_code)]", "//! #![forbid(unsafe_code)]",
                     "#![cfg_attr(test, forbid(unsafe_code))]"):
            with self.subTest(attr):
                self.write("rust/qvm/src/lib.rs", f"#![no_std]\n{attr}\n")
                self.rejected("qvm/src/lib.rs: needs", self.CHECK)

    def test_every_root_counts(self):
        self.write("rust/qvm/build.rs", "fn main() {}\n")
        self.rejected("qvm/build.rs: needs", self.CHECK)

    def test_only_listed_crates_are_exempt(self):
        self.add_crate("host-web", lib="")
        self.lock()
        self.ok(self.CHECK)
        self.add_crate("runtime", lib="")
        self.lock()
        self.rejected("runtime/src/lib.rs: needs", self.CHECK)

    def test_engine_crate_forbids_unsafe(self):
        # Engine is safe Rust (no unsafe exemption in guardrails.toml).
        self.add_crate("engine", lib="#![no_std]\n")
        self.lock()
        self.rejected("engine/src/lib.rs: needs", self.CHECK)


class NoGlobals(Fixture):
    CHECK = staticmethod(g.check_no_globals)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_accepts_immutable(self):
        self.append("rust/qvm/src/opcode.rs", """
            const N: usize = 2;
            struct Pair { a: u8, name: &'static str }
            static A: [u8; N] = [0; N];
            static B: &[(Pair, core::num::NonZeroU8)] = &[];
            static C: Option<fn(u32) -> &'static str> = None;
            // static mut D: u8 = 0;
        """)
        self.ok(self.CHECK)

    def test_rejects(self):
        cases = {
            "static mut X: u8 = 0;": "static mut",
            "fn f() { static mut X: u8 = 0; }": "static mut",
            "static X: core::sync::atomic::AtomicU32 = todo!();": "AtomicU32 is interior",
            "static X: [Mutex<u8>; 1] = [];": "Mutex is interior",
            "struct In(AtomicU8); struct Out { i: In } static X: Out = todo!();":
                "Out is interior",
            "type T = OnceLock<u8>; static X: T = T::new();": "T is interior",
            "use core::sync::atomic::AtomicU8 as Plain; static X: Plain = todo!();":
                "Plain is interior",
            "static X: other::Thing = other::NEW;": "cannot tell whether Thing",
            "use other::Thing as T; static X: T = other::NEW;": "cannot tell whether T ",
            "fn f(n: u8) { n as Thing; } static X: Thing = 0;": "cannot tell whether Thing",
            "static X: *const Thing = 0 as _;": "raw pointer",
            "macro_rules! m { ($t:ty) => { static X: $t = 0; } }": "macro variable",
            "macro_rules! m { ($n:ident) => { static $n: u8 = 0; } }": "cannot read",
            "m!(static);": "cannot read",
            "thread_local! { }": "thread_local!",
            "lazy_static! { static ref X: u8 = 0; }": "lazy_static!",
            'include!("x.txt");': "include! hides",
            '#[path = "x.txt"] mod x;': "#\\[path\\] hides",
            '#[cfg_attr(all(), path = "x.txt")] mod x;': "#\\[path\\] hides",
        }
        for code, pattern in cases.items():
            with self.subTest(code):
                self.write("rust/qvm/src/opcode.rs", code)
                self.rejected("opcode.rs:1: .*" + pattern, self.CHECK)

    def test_applies_to_the_binder_but_not_to_tests(self):
        self.write("rust/qvm/tests/x.rs", "static mut X: u8 = 0;")
        self.ok(self.CHECK)
        self.append("binder/src/lib.rs", "static mut X: u8 = 0;")
        self.rejected("binder/src/lib.rs:.*static mut", self.CHECK)

    def test_legacy_guest_exemption_names_crates_not_the_directory(self):
        # A named legacy guest crate keeps its state cell. Any
        # other file under guest/, including a future SDK game
        # crate that happens to live there, gets the full rule.
        self.write("guest/pushcube-game/src/lib.rs",
                   "static mut X: u8 = 0;")
        self.ok(self.CHECK)
        self.write("guest/new-sdk-game/src/lib.rs",
                   "static mut X: u8 = 0;")
        self.rejected("guest/new-sdk-game/src/lib.rs:1: static mut",
                      self.CHECK)

    def test_allocator_exemption_is_exact(self):
        # GlobalAlloc is static by language design, so exactly
        # one interior-mutable static is exempt: HEAP, in
        # rust/host-web/src/wasm.rs, once. The detail counts it
        # so the exemption stays visible in every run.
        heap = "static HEAP: core::sync::atomic::AtomicU32 = todo!();\n"
        self.write("rust/host-web/src/wasm.rs", heap)
        errors, detail = self.CHECK(g.Repo(self.root))
        self.assertEqual(errors, [])
        self.assertIn("1 allocator exemption", detail)

    def test_allocator_exemption_rejects_everything_else(self):
        heap = "static HEAP: core::sync::atomic::AtomicU32 = todo!();\n"
        events = "static EVENTS: core::sync::atomic::AtomicU32 = todo!();\n"
        cases = {
            # HEAP in any other file.
            ("rust/qvm/src/opcode.rs", heap):
                "opcode.rs:1: static HEAP: AtomicU32 is interior",
            # A second interior-mutable static beside HEAP.
            ("rust/host-web/src/wasm.rs", heap + events):
                "wasm.rs:2: static EVENTS: AtomicU32 is interior",
            # A differently named static in the exempt file.
            ("rust/host-web/src/wasm.rs", events):
                "wasm.rs:1: static EVENTS: AtomicU32 is interior",
            # A second HEAP in the exempt file: count is exact.
            ("rust/host-web/src/wasm.rs", heap + heap):
                "wasm.rs:2: static HEAP: AtomicU32 is interior",
            # The exemption covers interior mutability only.
            ("rust/host-web/src/wasm.rs",
             "static HEAP: *const u8 = core::ptr::null();\n"):
                "wasm.rs:1: static HEAP: raw pointer",
            ("rust/host-web/src/wasm.rs", "static mut HEAP: u8 = 0;\n"):
                "wasm.rs:1: static mut",
        }
        for (file, code), pattern in cases.items():
            with self.subTest(file=file, code=code):
                self.setUp()
                self.write(file, code)
                self.rejected(pattern, self.CHECK)


class FfiInPlace(Fixture):
    CHECK = staticmethod(g.check_ffi_in_place)

    def test_binder_and_host_web_are_exempt(self):
        self.write("rust/host-web/src/lib.rs", 'extern "C" fn f() {}')
        self.ok(self.CHECK)

    def test_rejects(self):
        for code in ('pub extern "C" fn f() {}', 'unsafe extern "C" { fn f(); }',
                     "extern fn f() {}", "extern { }", 'extern "system" fn f() {}',
                     "#[unsafe(no_mangle)] pub fn f() {}", "#[no_mangle] fn f() {}",
                     '#[unsafe(export_name = "f")] pub fn g() {}',
                     'macro_rules! m { () => { extern "C" fn f() {} } }'):
            for file in ("rust/qvm/src/opcode.rs", "rust/qvm/tests/x.rs", "tools/x.rs"):
                with self.subTest(code, file=file):
                    self.write(file, code)
                    self.rejected(f"{file}:1: ", self.CHECK)
                    self.write(file, "")

    def test_extern_crate_alloc_is_fine(self):
        self.write("rust/qvm/src/opcode.rs", "extern crate alloc;")
        self.ok(self.CHECK)


class DependenciesApproved(Fixture):
    CHECK = staticmethod(g.check_dependencies_approved)
    CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"

    def setUp(self):
        super().setUp()
        # A lock entry without a manifest entry would fail --locked, and a
        # real dependency would need the network. The packages are not at issue.
        packages = g.Repo(self.root).packages()
        patcher = unittest.mock.patch.object(g.Repo, "packages", lambda _: packages)
        patcher.start()
        self.addCleanup(patcher.stop)

    def add(self, lock, name="libm", version="0.2.11", source=CRATES_IO):
        self.append(lock, f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
                    + (f'source = "{source}"\n' if source else ""))

    def approve(self, version="0.2.11"):
        self.append("rust/DEPENDENCIES.md", f"| `libm` | {version} | correct rounding "
                    "| yes | 4 KB | none | MIT |\n")

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_unapproved_in_either_lock_file(self):
        for lock in ("rust/Cargo.lock", "binder/Cargo.lock"):
            with self.subTest(lock):
                self.setUp()
                self.add(lock)
                self.rejected("libm 0.2.11 is locked but not in", self.CHECK)

    def test_approval_is_for_one_version(self):
        self.add("rust/Cargo.lock")
        self.approve()
        self.ok(self.CHECK)
        self.add("binder/Cargo.lock", version="0.2.12")
        self.rejected("libm 0.2.12 is locked but not in", self.CHECK)

    def test_stale_approval(self):
        self.approve()
        self.rejected("libm 0.2.11 is in rust/DEPENDENCIES.md but not locked", self.CHECK)

    def test_incomplete_approval(self):
        self.add("rust/Cargo.lock")
        for row in ("| `libm` | 0.2.11 | hard |",
                    "| `libm` | 0.2.11 | hard | yes | | none | MIT |"):
            with self.subTest(row):
                self.write("rust/DEPENDENCIES.md", row + "\n")
                self.rejected("(?s)libm needs all of.*libm 0.2.11 is locked but not in",
                              self.CHECK)

    def test_banned_even_if_approved(self):
        check = g.check_no_banned_crates
        self.add("rust/Cargo.lock")
        self.ok(check)
        for name in ("wgpu-core", "winit", "bevy_ecs", "hecs", "slotmap", "tokio",
                     "wasm-bindgen", "wasm_bindgen_futures", "web-sys", "image"):
            for lock in ("rust/Cargo.lock", "binder/Cargo.lock"):
                with self.subTest(name, lock=lock):
                    before = (self.root / lock).read_text()
                    self.add(lock, name=name)
                    self.append("rust/DEPENDENCIES.md",
                                f"| `{name}` | 0.2.11 | a | b | c | d | e |\n")
                    self.rejected(f"{lock}: {name} is banned", check)
                    self.write(lock, before)

    def test_other_sources(self):
        self.approve()
        for source in ("git+https://example.com/libm#abc", None):
            with self.subTest(source):
                self.add("rust/Cargo.lock", source=source)
                self.rejected("libm does not come from crates.io", self.CHECK)


class ChecksHaveTeeth(Fixture):
    CHECK = staticmethod(g.check_checks_have_teeth)
    GOOD = {"commands": [["{python}", "check.py", "--negative-test"]]}

    def check(self, manifest=GOOD, script='"--negative-test"', readme="Negative test: x"):
        d = "harness/checks/new/"
        self.write(d + "check.json", json.dumps(manifest))
        self.write(d + "check.py", script)
        self.write(d + "README.md", readme)

    def test_good_check(self):
        self.ok(self.CHECK)
        self.check()
        self.ok(self.CHECK)

    def test_rejects(self):
        self.check(manifest={})
        self.rejected("new: no usable check.json", self.CHECK)
        self.check(manifest={"commands": [["{python}", "check.py"]]})
        self.rejected("new: no command in check.json runs", self.CHECK)
        self.check(script="pass")
        self.rejected("new: check.py does not implement", self.CHECK)
        self.check(readme="A check.")
        self.rejected("new: README.md does not document", self.CHECK)
        (self.root / "harness/checks/new/check.json").unlink()
        self.rejected("new: no usable check.json", self.CHECK)

    def test_no_checks_at_all(self):
        shutil.rmtree(self.root / "harness/checks")
        self.rejected("has no checks", self.CHECK)


RETIRED = """
[[retired]]
symbol = "VM_CallInterpreted"
source = "engine/code/qcommon/vm_interpreted.c"
slice = "4.1"
check = "qvm-opcodes"
"""
RETIRED_FILE = RETIRED.replace('symbol = "VM_CallInterpreted"\n', "")


class Manifests(Fixture):
    CHECK = staticmethod(g.check_manifests)

    def test_good_entry(self):
        self.ok(self.CHECK)
        self.append("binder/retired.toml", RETIRED)
        self.ok(self.CHECK)

    def test_bad_seams(self):
        for old, new, pattern in (
                ("pointers = []", "", "wrong set of fields"),
                ('"c-to-rust"\n', '"sideways"\n', "direction 'sideways'"),
                ('removed_by = "4.1"', 'removed_by = ""', "must not be empty"),
                ("pointers = []", 'pointers = [{name = "p"}]', "needs name, owner")):
            with self.subTest(pattern):
                self.setUp()
                self.replace("binder/seams.toml", old, new)
                self.rejected(pattern, self.CHECK)

    def test_bad_retired(self):
        for old, new, pattern in (
                ('slice = "4.1"\n', "", "wrong set of fields"),
                ('"qvm-opcodes"', '"nope"', "no check 'nope'"),
                ("engine/code/qcommon/vm_interpreted.c", "vm.c", "must be a C file")):
            with self.subTest(pattern):
                self.setUp()
                self.append("binder/retired.toml", RETIRED.replace(old, new))
                self.rejected(pattern, self.CHECK)

    def test_retired_scope(self):
        self.append("binder/retired.toml",
                    RETIRED_FILE + 'scope = "product"\n')
        self.ok(self.CHECK)
        self.setUp()
        self.append("binder/retired.toml",
                    RETIRED_FILE + 'scope = "harness"\n')
        self.rejected("scope 'harness'", self.CHECK)

    def test_feature_seam(self):
        # feature = "cbot" (profiling-only seam): accepted only when
        # the binder declares that Cargo feature. A typo would make
        # the seam unconditionally absent and the artifact check
        # vacuous, so it is rejected here.
        self.append("binder/seams.toml", 'feature = "cbot"\n')
        self.rejected("feature 'cbot' is not a binder Cargo feature",
                      self.CHECK)
        self.append("binder/Cargo.toml", '\n[features]\ncbot = []\n')
        self.ok(self.CHECK)

    def test_unknown_table(self):
        self.append("binder/retired.toml", RETIRED.replace("[[retired]]", "[[retird]]"))
        self.rejected("unknown keys", self.CHECK)


GL_SEAM = """
[[seam]]
symbol = "glClear"
kind = "contract"
direction = "rust-to-c"
callers = ["binder/src/gl.rs (WebGl2)"]
pointers = []
removed_by = "E4.6 renderer and shim internalization"
"""


class TargetImports(Fixture):
    CHECK = staticmethod(g.check_target_imports)

    def test_good_target(self):
        self.ok(self.CHECK)
        self.append("binder/seams.toml", GL_SEAM)
        self.append("rust/host-imports-target.txt", "gl.glClear\n")
        self.write("rust/wasm-imports.txt", "# current\n_glClear\n")
        self.write("rust/host-web/src/gl_imports.rs",
                   "#[link(wasm_import_module = \"gl\")]\n"
                   "unsafe extern \"C\" { fn glClear(mask: u32); }\n")
        self.ok(self.CHECK)

    def test_gl_imports_drift(self):
        self.append("binder/seams.toml", GL_SEAM)
        self.append("rust/host-imports-target.txt", "gl.glClear\n")
        self.write("rust/wasm-imports.txt", "# current\n_glClear\n")
        self.write("rust/host-web/src/gl_imports.rs",
                   "unsafe extern \"C\" { fn glFinish(); }\n")
        self.rejected("gl.glFinish is declared in gl_imports.rs", self.CHECK)
        self.rejected("gl.glClear is in the target allowlist but "
                      "not declared in gl_imports.rs", self.CHECK)

    def test_bad_shape(self):
        for extra, pattern in (
                ("log.write\n", "listed twice"),
                ("write\n", "is not module.name"),
                ("env.write\n", "unknown group 'env'"),
                ("gl.glClear\n", "not a binder GL seam")):
            with self.subTest(pattern):
                self.setUp()
                self.append("rust/host-imports-target.txt", extra)
                self.rejected(pattern, self.CHECK)

    def test_gl_drift(self):
        # A binder GL seam missing from the target, and a target
        # GL name the current build does not import, both fail:
        # the rename must neither drop nor invent renderer calls.
        self.append("binder/seams.toml", GL_SEAM)
        self.rejected("gl.glClear is a binder GL seam", self.CHECK)
        self.append("rust/host-imports-target.txt", "gl.glClear\n")
        self.write("rust/wasm-imports.txt", "# current\n_glFinish\n")
        self.rejected("gl.glFinish is imported today", self.CHECK)
        self.rejected("gl.glClear is in the target allowlist but "
                      "not imported today", self.CHECK)

    def test_missing_file(self):
        (self.root / "rust/host-imports-target.txt").unlink()
        self.rejected("host-imports-target.txt is missing", self.CHECK)


class SeamsDeclared(Fixture):
    def check(self, *lines):
        nm = self.root / "nm"
        nm.write_text("#!/bin/sh\ncat <<'X'\nlib.o:\n" + "\n".join(lines) + "\nX\n")
        nm.chmod(0o755)
        return self.errors(g.check_seams_declared, Path("lib.a"), str(nm))

    EXPORT = f"00000001 T {PROBE}"
    TABLE = "         U __indirect_function_table"

    def test_match(self):
        self.assertEqual(self.check(self.TABLE, self.EXPORT), "")

    def test_mismatches(self):
        self.assertIn("extra is exported but not", self.check(self.EXPORT, "00000002 T extra"))
        self.assertIn("extra is exported but not", self.check(self.EXPORT, "00000002 W extra"))
        self.assertIn("Com_Error is imported but not",
                      self.check(self.EXPORT, "         U Com_Error"))
        self.assertIn(f"{PROBE} is a c-to-rust seam in seams.toml but not exported",
                      self.check(self.TABLE))

    def test_unused_import_seam(self):
        self.append("binder/seams.toml", '[[seam]]\nsymbol = "f"\ndirection = "rust-to-c"\n')
        self.assertIn("f is a rust-to-c seam in seams.toml but not imported",
                      self.check(self.EXPORT))

    def feature_seam(self):
        self.append("binder/seams.toml", 'feature = "cbot"\n')
        self.append("binder/Cargo.toml", '\n[features]\ncbot = []\n')

    def test_feature_seam_absent_without_feature(self):
        # Distribution build: the gated seam must be absent, and its
        # absence is required, not a missing-seam error.
        self.feature_seam()
        self.assertEqual(self.check(self.TABLE), "")

    def test_feature_seam_present_without_feature(self):
        # The leak: cbot exported in a build that must not carry it.
        self.feature_seam()
        self.assertIn("feature 'cbot' seam but is exported in a build "
                      "without that feature", self.check(self.EXPORT))

    def test_feature_seam_with_feature(self):
        self.feature_seam()
        nm = self.root / "nm"
        nm.write_text("#!/bin/sh\ncat <<'X'\nlib.o:\n" + self.EXPORT + "\nX\n")
        nm.chmod(0o755)
        self.ok(g.check_seams_declared, Path("lib.a"), str(nm),
                features=("cbot",))
        # With the feature declared, absence is again an error: the
        # profiling build was supposed to carry it.
        nm.write_text("#!/bin/sh\ncat <<'X'\nlib.o:\n" + self.TABLE + "\nX\n")
        self.rejected("but not exported", g.check_seams_declared,
                      Path("lib.a"), str(nm), features=("cbot",))

    def test_unknown_feature_flag(self):
        # A typo'd --feature must not silently judge the wrong build.
        self.assertEqual(g.unknown_features([], ("nope",)),
                         ["--feature nope: no seam in seams.toml "
                          "declares it"])
        self.feature_seam()
        nm = self.root / "nm"
        nm.write_text("#!/bin/sh\ncat <<'X'\nlib.o:\n" + self.TABLE + "\nX\n")
        nm.chmod(0o755)
        self.rejected("--feature nope: no seam", g.check_seams_declared,
                      Path("lib.a"), str(nm), features=("nope",))

    def test_nm_failure(self):
        self.rejected("lib.a", g.check_seams_declared, Path("/nonexistent/lib.a"), "false")


class Retired(Fixture):
    RUST = "rust/libidt3_binder.a(x.o)"
    VM = "CMakeFiles/ioquake3.dir/code/qcommon/vm_interpreted.c.o"
    OTHER = "CMakeFiles/ioquake3.dir/code/client/other.c.o"

    def link_map(self, name, *entries):
        lines = ["    Addr      Off     Size Out     In      Symbol",
                 "       -    540a7      1c4 CODE"]
        for obj, symbol in [(self.RUST, PROBE), *entries]:
            lines += [f"       -    540a7      1c4         {obj}:({symbol})",
                      f"       -    540a7      1c4                 {symbol}"]
        self.write(name, "\n".join(lines))
        return self.root / name

    def check(self, product, reference):
        return self.errors(g.check_retired, self.link_map("p.map", *product),
                           self.link_map("r.map", *reference))

    def test_empty_manifest_is_reported_as_vacuous(self):
        errors, note = g.check_retired(g.Repo(self.root), self.link_map("p.map"),
                                       self.root / "missing")
        self.assertEqual(errors, [])
        self.assertIn("VACUOUS", note)

    def test_symbol(self):
        self.append("binder/retired.toml", RETIRED)
        sym = "VM_CallInterpreted"
        self.assertEqual(self.check([], [(self.VM, sym)]), "")
        self.assertIn("still linked", self.check([(self.VM, sym)], [(self.VM, sym)]))
        self.assertIn("still linked", self.check([(self.VM, sym + ".12")], [(self.VM, sym)]))
        self.assertIn("not in the reference", self.check([], []))
        self.assertIn("not in the reference", self.check([], [(self.OTHER, sym)]))

    def test_symbol_that_moved_or_changed_language(self):
        self.append("binder/retired.toml", RETIRED)
        sym = "VM_CallInterpreted"
        reference = [(self.VM, sym)]
        self.assertIn("still linked from " + self.OTHER,
                      self.check([(self.OTHER, sym)], reference))
        self.assertEqual(self.check([(self.RUST, sym)], reference), "")
        self.assertEqual(self.check([(self.OTHER, sym)], [*reference, (self.OTHER, sym)]), "")

    def test_variable(self):
        self.append("binder/retired.toml", RETIRED)
        entry = (self.VM, ".bss.VM_CallInterpreted")
        self.assertIn("still linked", self.check([entry], [entry]))

    def test_whole_file(self):
        self.append("binder/retired.toml", RETIRED_FILE)
        entry = (self.VM, "anything")
        self.assertEqual(self.check([(self.OTHER, "x")], [entry]), "")
        self.assertIn("still linked: anything", self.check([entry], [entry]))
        self.assertIn("not in the reference", self.check([], []))

    def test_product_scope_retired(self):
        # Product-scoped: harness map must still link it (the
        # retained reference), product map must not.
        self.append("binder/retired.toml",
                    RETIRED_FILE + 'scope = "product"\n')
        entry = (self.VM, "anything")
        self.assertEqual(self.check([entry], []), "")
        self.assertIn("not linked into the harness reference",
                      self.check([], []))
        self.write("prod.map",
                   "       -    540a7      1c4         "
                   "libhost.rlib(host.host.abc-cgu.0.rcgu.o):(f)\n")
        rust_map = self.root / "prod.map"
        self.ok(g.check_product_retired, rust_map)
        c_map = self.link_map("prod-c.map", entry)
        self.rejected("still linked into the product",
                      g.check_product_retired, c_map)
        self.rejected("non-Rust object linked into the product",
                      g.check_product_retired, c_map)

    def test_unlinked_seam_within_expiry_is_allowed(self):
        # Declared seam, dead C caller, linker GCs it: allowed until
        # unlinked_until, then it must be retired or re-linked.
        seam = (self.root / "binder/seams.toml").read_text()
        self.write("binder/seams.toml",
                   seam + 'unlinked_until = "2999-01-01"\n')
        self.write("c.map", f"       -    540a7      1c4         {self.VM}:(f)")
        errors, note = g.check_retired(
            g.Repo(self.root), self.root / "c.map", Path("x"))
        self.assertEqual(errors, [])
        self.assertIn("within expiry", note)

    def test_unlinked_seam_past_expiry_is_rejected(self):
        seam = (self.root / "binder/seams.toml").read_text()
        self.write("binder/seams.toml",
                   seam + 'unlinked_until = "2000-01-01"\n')
        self.write("c.map", f"       -    540a7      1c4         {self.VM}:(f)")
        self.rejected("has expired", g.check_retired,
                      self.root / "c.map", Path("x"))

    def test_feature_seam_unlinked_without_feature(self):
        # Distribution map: gated seam absent is required and noted,
        # not "not linked into the product".
        self.append("binder/seams.toml", 'feature = "cbot"\n')
        # A map without PROBE (link_map always links it).
        self.write("c.map", f"       -    540a7      1c4         {self.VM}:(f)")
        errors, note = g.check_retired(
            g.Repo(self.root), self.root / "c.map", Path("x"))
        self.assertEqual(errors, [])
        self.assertIn("feature seam(s) absent as required", note)

    def test_feature_seam_linked_without_feature(self):
        self.append("binder/seams.toml", 'feature = "cbot"\n')
        self.rejected("feature 'cbot' seam but is linked into a build "
                      "without that feature",
                      g.check_retired, self.link_map("p.map"), Path("x"))

    def test_feature_seam_with_feature(self):
        self.append("binder/seams.toml", 'feature = "cbot"\n')
        self.ok(g.check_retired, self.link_map("p.map"), Path("x"),
                features=("cbot",))
        self.write("c.map", f"       -    540a7      1c4         {self.VM}:(f)")
        self.rejected(f"seam {PROBE} is not linked", g.check_retired,
                      self.root / "c.map", Path("x"), features=("cbot",))

    def test_missing_or_foreign_inputs(self):
        self.write("empty.map", "")
        self.rejected("not a wasm-ld map", g.check_retired, self.root / "empty.map", Path("x"))
        self.rejected("is missing", g.check_retired, self.root / "nope.map", Path("x"))
        self.write("c.map", f"       -    540a7      1c4         {self.VM}:(f)")
        self.rejected(f"seam {PROBE} is not linked", g.check_retired,
                      self.root / "c.map", Path("x"))
        self.append("binder/retired.toml", RETIRED)
        self.rejected("run tools/build-reference-map.sh", g.check_retired,
                      self.link_map("p.map"), Path("/nonexistent"))


def leb(n):
    out = b""
    while True:
        n, byte = n >> 7, n & 0x7F
        if not n:
            return out + bytes([byte])
        out += bytes([byte | 0x80])


def module(*imports):
    """A Wasm module with the given (module, name, descriptor bytes)."""
    def s(text):
        return leb(len(text)) + text.encode()
    body = leb(len(imports)) + b"".join(s(m) + s(n) + d for m, n, d in imports)
    return (b"\0asm\1\0\0\0" + b"\x01" + leb(1) + b"\0"
            + b"\x02" + leb(len(body)) + body)


FUNC = b"\0\0"


class Artifact(Fixture):
    def setUp(self):
        super().setUp()
        self.wasm = self.root / "ioquake3.wasm"
        self.js = self.root / "ioquake3.js"
        self.allow("_exit", "_glClear")
        self.build(("a", "a", FUNC), ("a", "b", FUNC))

    def allow(self, *names):
        self.write("rust/wasm-imports.txt", "# comment\n" + "\n".join(names) + "\n")

    def build(self, *imports, js="x;wasmImports={a:_exit,b:_glClear,c:_fetch};y"):
        self.wasm.write_bytes(module(*imports))
        self.js.write_text(js)


class Imports(Artifact):
    def check(self):
        return self.errors(g.check_imports, self.wasm)

    def test_match(self):
        self.assertEqual(self.check(), "")

    def test_new_import(self):
        self.build(*(("a", n, FUNC) for n in "abc"))
        self.assertIn("_fetch is imported but not in", self.check())

    def test_stale_entry(self):
        self.build(("a", "a", FUNC))
        self.assertIn("_glClear is in rust/wasm-imports.txt but not imported", self.check())

    def test_import_the_js_does_not_explain(self):
        self.build(("a", "a", FUNC), ("a", "b", FUNC), ("a", "z", FUNC))
        self.assertIn("a.z is imported", self.check())

    def test_other_kinds(self):
        self.build(("a", "a", FUNC), ("a", "b", FUNC), ("env", "t", b"\1\x70\0\1"),
                   ("env", "m", b"\2\1\1\2"), ("env", "g", b"\3\x7f\0"), ("env", "e", b"\4\0\0"))
        for name in ("table env.t", "memory env.m", "global env.g", "tag env.e"):
            self.assertIn(name + " is imported", self.check())

    def test_without_js(self):
        self.js.unlink()
        self.assertIn("a.a is imported", self.check())
        self.allow("a.a", "a.b")
        self.assertEqual(self.check(), "")

    def test_unreadable(self):
        self.build(js="no table")
        self.assertIn("expected one plain wasmImports", self.check())
        self.build(js="wasmImports={a:()=>1}")
        self.assertIn("cannot read wasmImports entry", self.check())
        self.build(js="")
        self.wasm.write_bytes(b"nope")
        self.js.unlink()
        self.assertIn("is not a Wasm module", self.check())


class ProductImports(Fixture):
    def setUp(self):
        super().setUp()
        self.wasm = self.root / "host_web.wasm"
        self.append("rust/host-imports-target.txt", "gl.glClear\n")

    def check(self):
        return self.errors(g.check_product_imports, self.wasm)

    def test_subset_passes(self):
        self.wasm.write_bytes(module(("gl", "glClear", FUNC)))
        self.assertEqual(self.check(), "")

    def test_outside_target_rejected(self):
        for imports, pattern in (
                ((("env", "__syscall_openat", FUNC),), "env.__syscall_openat is imported"),
                ((("a", "x", FUNC),), "a.x is imported"),
                ((("gl", "glNope", FUNC),), "gl.glNope is imported"),
                ((("env", "m", b"\2\1\1\2"),), "memory env.m is imported")):
            with self.subTest(pattern):
                self.wasm.write_bytes(module(*imports))
                self.assertIn(pattern, self.check())

    def test_missing_product_fails(self):
        with self.assertRaises(FileNotFoundError):
            self.check()


class ProductCbotAbsent(Fixture):
    def test_marker_rejected(self):
        wasm = self.root / "host_web.wasm"
        wasm.write_bytes(module(("gl", "glClear", FUNC)) + b"cl_cbot")
        self.rejected("cbot marker 'cl_cbot'", g.check_product_cbot_absent, wasm)
        wasm.write_bytes(module(("gl", "glClear", FUNC)))
        self.ok(g.check_product_cbot_absent, wasm)


class CbotDefaultOff(Fixture):
    CHECK = staticmethod(g.check_cbot_default_off)

    def test_good(self):
        self.ok(self.CHECK)

    def test_default_cbot_rejected(self):
        self.write("rust/host-web/Cargo.toml",
                   PACKAGE.format("idt3-host-web")
                   + '[features]\ndefault = ["cbot"]\ncbot = ["runtime/cbot"]\n')
        self.rejected("default features enable cbot", self.CHECK)

    def test_engine_default_cbot_rejected(self):
        # host-web reaches runtime/cbot through engine's forwarding
        # feature once engine lands, so engine's manifest is judged
        # whenever present (and skipped cleanly when absent).
        self.write("rust/engine/Cargo.toml",
                   PACKAGE.format("idt3-engine")
                   + '[features]\ndefault = ["cbot"]\n'
                   + 'cbot = ["runtime/cbot"]\n')
        self.rejected("rust/engine/Cargo.toml: default features "
                      "enable cbot", self.CHECK)

    def test_policy_crate_default_cbot_rejected(self):
        self.write("rust/host-native/Cargo.toml",
                   PACKAGE.format("idt3-host-native")
                   + '[features]\ndefault = ["runtime/cbot"]\n')
        self.rejected("rust/host-native/Cargo.toml: default features "
                      "enable cbot", self.CHECK)

    def test_transitive_cbot_rejected(self):
        self.write("rust/runtime/Cargo.toml",
                   PACKAGE.format("idt3-runtime")
                   + '[features]\ndefault = ["instrument"]\n'
                   + 'instrument = ["dep:cbot"]\ncbot = ["dep:cbot"]\n')
        self.rejected("default features enable cbot", self.CHECK)


class DeterministicFloat(Fixture):
    CHECK = staticmethod(g.check_deterministic_float)

    def test_good(self):
        self.ok(self.CHECK)

    def test_mul_add_rejected(self):
        for code in (
            "pub fn f(a: f32, b: f32, c: f32) -> f32 { a.mul_add(b, c) }\n",
            "pub fn f(a: f64, b: f64, c: f64) -> f64 { f64::mul_add(a, b, c) }\n",
        ):
            with self.subTest(code):
                self.setUp()
                self.append("rust/qvm/src/opcode.rs", code)
                self.rejected("mul_add is disallowed", self.CHECK)

    def test_arch_rejected_outside_unsafe_crates(self):
        for code in (
            "pub fn f() { let _ = core::arch::wasm32::memory_size(0); }\n",
            "use std::arch::x86_64;\n",
            "use core::{mem, arch};\n",
        ):
            with self.subTest(code):
                self.setUp()
                self.append("rust/qvm/src/opcode.rs", code)
                self.rejected("(?:core|std)::arch is disallowed", self.CHECK)

    def test_arch_allowed_in_unsafe_exempt_crate(self):
        self.append("binder/src/lib.rs",
                    "pub fn trap() -> ! { core::arch::wasm32::unreachable() }\n")
        self.ok(self.CHECK)

    def test_arch_rejected_in_engine_crate(self):
        self.add_crate(
            "engine",
            lib="#![no_std]\n#![forbid(unsafe_code)]\n"
                "pub fn f() { let _ = core::arch::wasm32::memory_size(0); }\n",
        )
        self.lock()
        self.rejected("core::arch is disallowed", self.CHECK)

    def test_comments_and_strings_ignored(self):
        self.append("rust/qvm/src/opcode.rs",
                    '// core::arch and x.mul_add(y, z)\n'
                    'pub const NOTE: &str = "core::arch::wasm32 mul_add";\n')
        self.ok(self.CHECK)


class Size(Artifact):
    def test_size_is_reported_never_gated(self):
        for file in (self.wasm, self.js):
            file.write_bytes(bytes(10_000_000))
            errors, note = g.check_size(g.Repo(self.root), self.wasm)
            self.assertEqual(errors, [])
            self.assertIn(f"{file.name} 10,000,000 bytes", note)
            file.write_bytes(b"")

    def test_product_size_pair(self):
        wasm = self.root / "host_web.wasm"
        js = self.root / "host.js"
        wasm.write_bytes(bytes(123))
        js.write_bytes(bytes(45))
        errors, note = g.check_size(g.Repo(self.root), wasm, "product")
        self.assertEqual(errors, [])
        self.assertIn("host_web.wasm 123 bytes", note)
        self.assertIn("host.js 45 bytes", note)


class CommandLine(Fixture):
    def main(self, *args):
        with contextlib.redirect_stdout(io.StringIO()) as out:
            return g.main([*args, "--root", str(self.root)]), out.getvalue()

    def test_exit_status(self):
        self.assertEqual(self.main("source")[0], 0)
        self.append("rust/qvm/src/lib.rs", "static mut X: u8 = 0;\n")
        code, out = self.main("source")
        self.assertEqual(code, 1)
        self.assertIn("FAIL no globals", out)

    def test_missing_build_fails_every_artifact_check(self):
        code, out = self.main("harness", "--nm", "false")
        self.assertEqual(code, 1)
        self.assertEqual(out.count("FAIL "), 4)
        code, out = self.main("product")
        self.assertEqual(code, 1)
        self.assertEqual(out.count("FAIL "), 4)

    def test_needs_reference(self):
        self.assertEqual(self.main("needs-reference")[0], 1)
        self.append("binder/retired.toml", RETIRED)
        self.assertEqual(self.main("needs-reference")[0], 0)


PRODUCT = ROOT / "dist/host_web.wasm"


@unittest.skipUnless(PRODUCT.exists(),
                     "needs tools/build.sh output at dist/host_web.wasm")
class RealProduct(Fixture):
    """Seeded violations against the real shipped raw module."""

    def setUp(self):
        super().setUp()
        self.copy("rust/host-imports-target.txt")

    def test_real_product(self):
        self.ok(g.check_product_imports, PRODUCT)
        self.ok(g.check_product_cbot_absent, PRODUCT)
        errors, note = g.check_size(g.Repo(self.root), PRODUCT, "product")
        self.assertEqual(errors, [])
        self.assertIn("host_web.wasm", note)
        self.assertIn("host.js", note)

    def test_unlisted_real_import(self):
        name = min(f"{m}.{f}" for k, m, f in g.wasm_imports(PRODUCT)
                   if k == "func")
        self.replace("rust/host-imports-target.txt", f"\n{name}\n", "\n")
        self.rejected(f"^{name} is imported", g.check_product_imports, PRODUCT)

    def test_retired_absent_real_map(self):
        product_map = ROOT / "build/host_web.map"
        if not product_map.exists():
            self.skipTest("needs tools/build.sh product map")
        self.copy("binder/retired.toml")
        self.ok(g.check_product_retired, product_map)
        seeded = self.root / "seeded.map"
        seeded.write_text(product_map.read_text() +
                          "       -    540a7      1c4         "
                          "CMakeFiles/ioquake3.dir/code/qcommon/"
                          "common.c.o:(Com_Init)\n")
        self.rejected("common.c is still linked into the product",
                      g.check_product_retired, seeded)

    def test_cbot_marker_injected(self):
        wasm = self.root / "host_web.wasm"
        wasm.write_bytes(PRODUCT.read_bytes() + b"CBOT active")
        self.rejected("cbot marker 'CBOT active'",
                      g.check_product_cbot_absent, wasm)


BUILD = {"wasm": ROOT / "dist-harness/ioquake3.wasm", "map": ROOT / "build/ioquake3.map",
         "lib": ROOT / "build/rust/libidt3_binder.a"}
REFERENCE = ROOT / "build/reference.map"


@unittest.skipUnless(shutil.which("emnm") and all(p.exists() for p in BUILD.values()),
                     "needs emsdk on PATH and tools/build-harness.sh output")
class RealArtifacts(Fixture):
    """The same violations, against the real library, map and product."""

    def setUp(self):
        super().setUp()
        for file in ("binder/seams.toml", "binder/retired.toml", "rust/wasm-imports.txt"):
            self.copy(file)

    def test_real_build(self):
        # Product default since the M5 flip: rust-pc + rust-botlib
        # seams present and linked, cbot seams absent.
        self.ok(g.check_seams_declared, BUILD["lib"], "emnm",
                features=g.PRODUCT_FEATURES)
        self.ok(g.check_retired, BUILD["map"], REFERENCE,
                features=g.PRODUCT_FEATURES)
        self.ok(g.check_size, BUILD["wasm"], "harness")
        self.ok(g.check_imports, BUILD["wasm"])

    def test_product_features_required(self):
        # Negative: judging the default build as an escape-hatch
        # build (features off) must fail on the linked rust-pc and
        # rust-botlib seams, not excuse them.
        self.rejected("feature 'rust-pc' seam but is exported",
                      g.check_seams_declared, BUILD["lib"], "emnm",
                      features=())
        self.rejected("feature 'rust-botlib' seam but is imported",
                      g.check_seams_declared, BUILD["lib"], "emnm",
                      features=("rust-pc",))
        self.rejected("feature 'rust-pc' seam but is linked",
                      g.check_retired, BUILD["map"], REFERENCE,
                      features=("rust-botlib",))

    def test_undeclared_and_missing_seam(self):
        exported, _ = g.library_symbols(BUILD["lib"], "emnm")
        symbol = min(exported)
        self.replace("binder/seams.toml", f'"{symbol}"', '"something_else"')
        self.rejected(f"^{symbol} is exported but not(.|\n)*something_else is a c-to-rust",
                      g.check_seams_declared, BUILD["lib"], "emnm",
                      features=g.PRODUCT_FEATURES)
        self.rejected("something_else is not linked", g.check_retired,
                      BUILD["map"], REFERENCE, features=g.PRODUCT_FEATURES)

    def test_size_report_never_gates_real_build(self):
        errors, note = g.check_size(g.Repo(self.root), BUILD["wasm"], "harness")
        self.assertEqual(errors, [])
        self.assertIn("ioquake3.wasm", note)

    def test_unlisted_import(self):
        name = min(g.host_imports(BUILD["wasm"]))
        self.replace("rust/wasm-imports.txt", f"\n{name}\n", "\n")
        self.rejected(f"^{name} is imported", g.check_imports, BUILD["wasm"])

    # Com_Init is C until the very end.
    INIT = RETIRED.replace("VM_CallInterpreted", "Com_Init").replace("vm_interpreted", "common")

    @unittest.skipUnless(REFERENCE.exists(), "needs tools/build-reference-map.sh")
    def test_retired_but_still_linked(self):
        for entry in (self.INIT, self.INIT.replace('symbol = "Com_Init"\n', "")):
            self.append("binder/retired.toml", entry)
            self.rejected("still linked", g.check_retired, BUILD["map"],
                          REFERENCE, features=g.PRODUCT_FEATURES)
            self.copy("binder/retired.toml")

    @unittest.skipUnless(REFERENCE.exists(), "needs tools/build-reference-map.sh")
    def test_retired_but_never_there(self):
        self.append("binder/retired.toml", self.INIT.replace("Com_Init", "Com_Nope"))
        self.rejected("^Com_Nope .* is not in the reference build$",
                      g.check_retired, BUILD["map"], REFERENCE,
                      features=g.PRODUCT_FEATURES)


if __name__ == "__main__":
    unittest.main()
