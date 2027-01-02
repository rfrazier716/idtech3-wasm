"""Every guardrail must reject a deliberate violation and accept the real tree.

  python3 -m unittest discover tools/tests -v

Violations are seeded into a small repository in a temporary directory, so
that the tests do not depend on how far the rewrite is; only the policy in
rust/guardrails.toml is the real one. Needs cargo and the pinned toolchain.
Artifact checks run on synthetic Wasm, linker maps and nm output. RealTree
checks this repository. RealProduct seeds violations against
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
    "rust/host-web/Cargo.toml": PACKAGE.format("idt3-host-web") + "[workspace]\n",
    "rust/host-web/src/lib.rs": "",
    "rust/host-web/Cargo.lock": LOCK.format("idt3-host-web"),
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
                      g.check_no_globals, g.check_ffi_in_place, g.check_dependencies_approved,
                      g.check_no_banned_crates,
                      g.check_checks_have_teeth,
                      g.check_target_imports, g.check_test_features_default_off,
                      g.check_tier_policy, g.check_tier_direction,
                      g.check_game_isolation, g.check_game_sides,
                      g.check_deterministic_tiers):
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

    def test_unlisted_dev_dependency_rejected(self):
        self.append("rust/guardrails.toml",
                    '\n[crate.ghost]\npath = "rust/abi"\n'
                    'deps = []\ndev_deps = ["nosuch"]\n')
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

    def test_dev_only_edge(self):
        # map-scripting's world-entities edge is dev_deps in the
        # policy: a dev-dependency passes, a normal one does not, so
        # the library cannot quietly link what only its tests use.
        self.add_crate("world-entities")
        self.add_crate("map-scripting",
                       '[dev-dependencies]\n'
                       'idt3-world-entities = { path = "../world-entities" }\n')
        self.lock()
        self.ok(self.CHECK)
        self.setUp()
        self.add_crate("world-entities")
        self.add_crate("map-scripting",
                       '[dependencies]\n'
                       'idt3-world-entities = { path = "../world-entities" }\n')
        self.lock()
        self.rejected("map-scripting -> world-entities is not an allowed edge",
                      self.CHECK)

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

    def test_applies_to_host_web_but_not_to_tests(self):
        self.write("rust/qvm/tests/x.rs", "static mut X: u8 = 0;")
        self.ok(self.CHECK)
        self.append("rust/host-web/src/lib.rs", "static mut X: u8 = 0;")
        self.rejected("rust/host-web/src/lib.rs:.*static mut", self.CHECK)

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

    def test_host_web_is_exempt(self):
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
        for lock in ("rust/Cargo.lock",):
            with self.subTest(lock):
                self.setUp()
                self.add(lock)
                self.rejected("libm 0.2.11 is locked but not in", self.CHECK)

    def test_approval_is_for_one_version(self):
        self.add("rust/Cargo.lock")
        self.approve()
        self.ok(self.CHECK)
        self.add("rust/Cargo.lock", version="0.2.12")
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
            for lock in ("rust/Cargo.lock",):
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




class TestFeaturesDefaultOff(Fixture):
    CHECK = staticmethod(g.check_test_features_default_off)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_rejects_direct_and_transitive_defaults(self):
        base = (ROOT / "rust/host-web/Cargo.toml").read_text()
        for features, name in (
                ('default = ["harness"]\nharness = []\n', "harness"),
                ('default = ["cbot"]\ncbot = []\n', "cbot"),
                ('default = ["tools"]\ntools = ["runtime/harness"]\n', "harness")):
            with self.subTest(features=features):
                text = base.split("[features]")[0] + "[features]\n" + features
                (self.root / "rust/host-web/Cargo.toml").write_text(text)
                self.rejected(f"default features enable {name}", self.CHECK)


def policy_entry(name, tier, deps=(), directory=None, **keys):
    """A [crate.*] entry for a fixture crate under rust/."""
    extra = "".join(f'{k} = {json.dumps(v)}\n' for k, v in keys.items())
    return (f'\n[crate.{name}]\npath = "rust/{directory or name}"\n'
            f'tier = "{tier}"\ndeps = {json.dumps(list(deps))}\n{extra}')


class TierPolicy(Fixture):
    CHECK = staticmethod(g.check_tier_policy)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_rejects(self):
        cases = {
            policy_entry("ghost", "engine"): "crate.ghost: tier 'engine' is not a listed tier",
            '\n[tier.later]\ndeps = ["contracts"]\nreserved = true\n'
            + policy_entry("ghost", "later"): "crate.ghost: tier later is reserved",
            policy_entry("ghost", "game", side="server"):
                "crate.ghost: a game-tier crate names its game",
            policy_entry("ghost", "game", game="cube", side="both"):
                "crate.ghost: side 'both' is not one of",
            policy_entry("ghost", "core", game="cube"):
                "crate.ghost: game is for game-tier crates only",
            policy_entry("ghost", "app", side="client"):
                "crate.ghost: side is for game-tier crates only",
            '\n[tier.extra]\ndeps = ["engine"]\n':
                "tier.extra: dependency engine is not a listed tier",
        }
        for entry, pattern in cases.items():
            with self.subTest(entry):
                self.setUp()
                self.append("rust/guardrails.toml", entry)
                self.rejected(pattern, self.CHECK)

    def test_missing_tier_rejected(self):
        self.replace("rust/guardrails.toml",
                     'path = "rust/qvm"\ntier = "legacy"\n', 'path = "rust/qvm"\n')
        self.rejected("crate.qvm: tier None is not a listed tier", self.CHECK)

    def test_game_crate_accepted(self):
        self.append("rust/guardrails.toml",
                    policy_entry("cube-server", "game", game="cube", side="server"))
        self.ok(self.CHECK)

    def test_sdk_crate_accepted(self):
        # The sdk tier is not reserved: an sdk crate with no game or
        # side is well formed.
        self.append("rust/guardrails.toml", policy_entry("kit", "sdk", ["contracts"]))
        self.ok(self.CHECK)


class TierFixture(Fixture):
    """Workspace crates with policy entries, for the tier rules."""

    def tiered(self, name, tier, deps=(), lib=SYSTEM, **keys):
        manifest = "".join(f'[dependencies]\nidt3-{d} = {{ path = "../{d}" }}\n'
                           if i == 0 else f'idt3-{d} = {{ path = "../{d}" }}\n'
                           for i, d in enumerate(deps))
        self.add_crate(name, manifest, lib=lib)
        self.append("rust/guardrails.toml", policy_entry(name, tier, deps, **keys))


class TierDirection(TierFixture):
    CHECK = staticmethod(g.check_tier_direction)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_allowed_edges(self):
        # core -> contracts, legacy -> core, app -> legacy: all in the table.
        self.tiered("eng", "core", ["abi"])
        self.tiered("adapter", "legacy", ["eng", "qvm"])
        self.tiered("shell", "app", ["adapter"])
        self.lock()
        self.ok(self.CHECK)

    def test_core_cannot_depend_on_legacy_sdk_or_game(self):
        # Seeded fault: a core crate with a normal, dev or build edge
        # to legacy (the fixture's qvm), to an sdk crate and to a game
        # crate.
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            with self.subTest(table):
                self.setUp()
                self.add_crate("eng", f'[{table}]\nidt3-qvm = {{ path = "../qvm" }}\n')
                self.append("rust/guardrails.toml", policy_entry("eng", "core", ["qvm"]))
                self.lock()
                self.rejected(r"eng \(core\) -> qvm \(legacy\)", self.CHECK)
        self.setUp()
        self.tiered("kit", "sdk")
        self.tiered("cube", "game", game="cube", side="shared")
        self.tiered("eng", "core", ["kit", "cube"])
        self.lock()
        self.rejected(r"eng \(core\) -> kit \(sdk\)", self.CHECK)
        self.rejected(r"eng \(core\) -> cube \(game\)", self.CHECK)

    def test_sdk_cannot_depend_on_game_or_legacy(self):
        # Seeded fault: an sdk crate depending on a game crate and on
        # legacy qvm.
        self.tiered("cube", "game", game="cube", side="shared")
        self.tiered("kit", "sdk", ["cube", "qvm"])
        self.lock()
        self.rejected(r"kit \(sdk\) -> cube \(game\)", self.CHECK)
        self.rejected(r"kit \(sdk\) -> qvm \(legacy\)", self.CHECK)

    def test_contracts_depend_only_on_contracts(self):
        # Seeded fault: a contracts crate with manifest edges to core
        # (eng) and legacy (qvm), and one granted by its deps list
        # alone. Its contracts -> contracts edge (abi) stays allowed.
        self.tiered("eng", "core", ["abi"])
        self.tiered("traits", "contracts", ["abi", "eng", "qvm"])
        self.lock()
        self.rejected(r"traits \(contracts\) -> eng \(core\), normal dependency",
                      self.CHECK)
        self.rejected(r"traits \(contracts\) -> qvm \(legacy\)", self.CHECK)
        self.assertNotRegex(self.errors(self.CHECK), r"-> abi")
        self.setUp()
        self.tiered("eng", "core", ["abi"])
        self.add_crate("traits", "")
        self.append("rust/guardrails.toml", policy_entry("traits", "contracts", ["eng"]))
        self.lock()
        self.rejected(r"traits \(contracts\) -> eng \(core\), granted by its deps list",
                      self.CHECK)

    def test_contracts_may_name_contracts(self):
        self.tiered("traits", "contracts", ["abi"])
        self.lock()
        self.ok(self.CHECK)

    def test_every_tier_but_contracts_may_name_foundation(self):
        # core, legacy, sdk, game and app crates each name a
        # foundation crate, as a normal dependency: all allowed.
        self.tiered("num", "foundation")
        self.tiered("eng", "core", ["num"])
        self.tiered("adapter", "legacy", ["num"])
        self.tiered("kit", "sdk", ["num"])
        self.tiered("cube", "game", ["num"], game="cube", side="shared")
        self.tiered("shell", "app", ["num"])
        self.lock()
        self.ok(self.CHECK)

    def test_foundation_depends_on_nothing(self):
        # Seeded fault: a foundation crate with manifest edges to
        # contracts (abi), core, legacy (qvm), sdk, game and another
        # foundation crate; and, separately, one granted by its deps
        # list alone.
        self.tiered("eng", "core")
        self.tiered("kit", "sdk")
        self.tiered("cube", "game", game="cube", side="shared")
        self.tiered("base", "foundation")
        self.tiered("num", "foundation", ["abi", "eng", "qvm", "kit", "cube", "base"])
        self.lock()
        for dst in (r"abi \(contracts\)", r"eng \(core\)", r"qvm \(legacy\)",
                    r"kit \(sdk\)", r"cube \(game\)", r"base \(foundation\)"):
            self.rejected(rf"num \(foundation\) -> {dst}, normal dependency: "
                          "foundation may not depend on", self.CHECK)
        self.setUp()
        self.add_crate("num", "")
        self.append("rust/guardrails.toml", policy_entry("num", "foundation", ["abi"]))
        self.lock()
        self.rejected(r"num \(foundation\) -> abi \(contracts\), granted by its deps list",
                      self.CHECK)

    def test_contracts_cannot_depend_on_foundation(self):
        # Seeded fault: a contracts crate naming a foundation crate, as
        # a normal and as a dev dependency.
        for table in ("dependencies", "dev-dependencies"):
            with self.subTest(table):
                self.setUp()
                self.tiered("num", "foundation")
                self.add_crate("traits", f'[{table}]\nidt3-num = {{ path = "../num" }}\n')
                self.append("rust/guardrails.toml",
                            policy_entry("traits", "contracts", ["num"]))
                self.lock()
                self.rejected(r"traits \(contracts\) -> num \(foundation\)", self.CHECK)

    def test_real_foundation_crate_is_a_leaf(self):
        # The real policy: deterministic-math is foundation with an
        # empty deps list, and the foundation tier grants nothing.
        import tomllib
        policy = tomllib.loads((ROOT / "rust/guardrails.toml").read_text())
        self.assertEqual(policy["tier"]["foundation"]["deps"], [])
        self.assertTrue(policy["tier"]["foundation"]["deterministic"])
        self.assertEqual(policy["crate"]["deterministic-math"]["tier"], "foundation")
        self.assertEqual(policy["crate"]["deterministic-math"]["deps"], [])
        self.assertNotIn("foundation", policy["tier"]["contracts"]["deps"])

    def test_per_crate_deps_cannot_widen_the_tier(self):
        # Seeded fault: the crate's own deps list grants the edge, the
        # tier table does not. check_dependency_direction passes; this
        # rule must still reject.
        self.tiered("eng", "core", ["qvm"])
        self.lock()
        self.ok(g.check_dependency_direction)
        self.rejected(r"eng \(core\) -> qvm \(legacy\)", self.CHECK)


class GameIsolation(TierFixture):
    CHECK = staticmethod(g.check_game_isolation)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_own_game_accepted(self):
        self.tiered("cube-shared", "game", ["abi"], game="cube", side="shared")
        self.tiered("cube-server", "game", ["cube-shared"], game="cube", side="server")
        self.lock()
        self.ok(self.CHECK)

    def test_other_game_rejected(self):
        # Seeded fault: cube-server names ball-shared, a crate of game
        # "ball".
        self.tiered("ball-shared", "game", game="ball", side="shared")
        self.tiered("cube-server", "game", ["ball-shared"], game="cube", side="server")
        self.lock()
        self.rejected("cube-server .*ball-shared", self.CHECK)

    def test_renamed_dev_build_and_target_dependencies(self):
        # Seeded fault: the same edge as a renamed dependency whose key
        # looks like the crate's own game, and as a dev, build and
        # target-specific dependency.
        for table in ("dependencies", "dev-dependencies", "build-dependencies",
                      "target.'cfg(unix)'.dependencies"):
            with self.subTest(table):
                self.setUp()
                self.tiered("ball-shared", "game", game="ball", side="shared")
                self.add_crate("cube-server", f'[{table}]\ncube-shared = {{ package = '
                               '"idt3-ball-shared", path = "../ball-shared" }\n')
                self.append("rust/guardrails.toml", policy_entry(
                    "cube-server", "game", ["ball-shared"], game="cube", side="server"))
                self.lock()
                kind = {"dev-dependencies": "dev", "build-dependencies": "build"}.get(
                    table, "normal")
                self.rejected(f"cube-server .*ball-shared .*, {kind} dependency:", self.CHECK)

    def test_deps_list_grant_alone_rejected(self):
        # Seeded fault: no manifest edge, but cube-server's deps list
        # grants ball-shared.
        self.tiered("ball-shared", "game", game="ball", side="shared")
        self.tiered("cube-server", "game", game="cube", side="server")
        self.replace("rust/guardrails.toml",
                     'path = "rust/cube-server"\ntier = "game"\ndeps = []',
                     'path = "rust/cube-server"\ntier = "game"\ndeps = ["ball-shared"]')
        self.lock()
        self.rejected("cube-server .*ball-shared .*, granted by its deps list:", self.CHECK)


class GameSides(TierFixture):
    CHECK = staticmethod(g.check_game_sides)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_server_names_own_client_rejected(self):
        # Seeded fault: cube-server depends on cube-client.
        self.tiered("cube-client", "game", game="cube", side="client")
        self.tiered("cube-server", "game", ["cube-client"], game="cube", side="server")
        self.lock()
        self.rejected("cube-server .*cube-client", self.CHECK)

    def test_server_names_own_client_through_shared_rejected(self):
        # Seeded fault: cube-server -> cube-shared -> cube-client, and
        # the same as a dev dependency of the server.
        self.tiered("cube-client", "game", game="cube", side="client")
        self.tiered("cube-shared", "game", ["cube-client"], game="cube", side="shared")
        self.tiered("cube-server", "game", ["cube-shared"], game="cube", side="server")
        self.lock()
        self.rejected("cube-server -> cube-shared -> cube-client", self.CHECK)

    def test_server_names_own_client_as_dev_dependency_rejected(self):
        self.tiered("cube-client", "game", game="cube", side="client")
        self.add_crate("cube-server", '[dev-dependencies]\nidt3-cube-client = '
                       '{ path = "../cube-client" }\n')
        self.append("rust/guardrails.toml", policy_entry(
            "cube-server", "game", ["cube-client"], game="cube", side="server"))
        self.lock()
        self.rejected("cube-server -> cube-client \\(dev dependency\\)", self.CHECK)

    def test_other_games_client_is_isolations_to_reject(self):
        # Not this rule: a server naming another game's client is a
        # game-isolation fault, which that rule reports.
        self.tiered("ball-client", "game", game="ball", side="client")
        self.tiered("cube-server", "game", ["ball-client"], game="cube", side="server")
        self.lock()
        self.ok(self.CHECK)
        self.rejected("cube-server .*ball-client", g.check_game_isolation)

    def test_shared_and_client_to_shared_accepted(self):
        self.tiered("cube-shared", "game", game="cube", side="shared")
        self.tiered("cube-client", "game", ["cube-shared"], game="cube", side="client")
        self.tiered("cube-server", "game", ["cube-shared"], game="cube", side="server")
        self.lock()
        self.ok(self.CHECK)


class DeterministicTiers(TierFixture):
    CHECK = staticmethod(g.check_deterministic_tiers)

    def test_unmodified(self):
        self.ok(self.CHECK)

    def test_policy_flags_cannot_exempt(self):
        # Seeded fault: std = true and unsafe = true on a game crate.
        for flag in ("std", "unsafe"):
            with self.subTest(flag):
                self.setUp()
                self.tiered("cube", "game", game="cube", side="shared", **{flag: True})
                self.lock()
                self.rejected(f"cube: {flag} = true", self.CHECK)

    def test_attributes_required(self):
        # Seeded fault: a contracts crate root without #![no_std],
        # then without #![forbid(unsafe_code)].
        for lib in ("#![forbid(unsafe_code)]\n", "#![no_std]\n"):
            with self.subTest(lib):
                self.setUp()
                self.tiered("traits", "contracts", lib=lib)
                self.lock()
                self.rejected("traits/src/lib.rs", self.CHECK)

    def test_no_statics_at_all(self):
        # Seeded fault: an immutable static in a game crate, which the
        # engine-wide no-globals check accepts.
        self.tiered("cube", "game", game="cube", side="shared",
                    lib=SYSTEM + "static N: u8 = 0;\n")
        self.lock()
        self.ok(g.check_no_globals)
        self.rejected("cube/src/lib.rs:3: static", self.CHECK)

    def stand_in(self, name):
        """An offline local package with a banned name, outside the
        workspace directory, so it is a path dependency, not a member."""
        self.write(f"vendor/{name}/Cargo.toml", PACKAGE.format(name))
        self.write(f"vendor/{name}/src/lib.rs", SYSTEM)
        return f'{name} = {{ path = "../../vendor/{name}" }}\n'

    def test_nondeterministic_crate_rejected(self):
        # Seeded fault: getrandom in the resolved graph of a game
        # crate, directly and through a core-free helper (transitive),
        # as a normal and as a dev dependency. A core crate with the
        # same dependency is accepted by this rule.
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            with self.subTest(table):
                self.setUp()
                dep = self.stand_in("getrandom")
                self.add_crate("cube", f"[{table}]\n{dep}")
                self.append("rust/guardrails.toml", policy_entry(
                    "cube", "game", game="cube", side="shared"))
                self.lock()
                self.rejected("cube: resolves getrandom 0.0.0", self.CHECK)
        self.setUp()
        self.write("vendor/helper/Cargo.toml", PACKAGE.format("helper")
                   + '[dependencies]\ngetrandom = { path = "../getrandom" }\n')
        self.write("vendor/helper/src/lib.rs", SYSTEM)
        self.stand_in("getrandom")
        self.add_crate("traits", '[dependencies]\nhelper = { path = "../../vendor/helper" }\n')
        self.append("rust/guardrails.toml", policy_entry("traits", "contracts"))
        self.lock()
        self.rejected("traits: resolves getrandom", self.CHECK)
        self.setUp()
        dep = self.stand_in("getrandom")
        self.add_crate("eng", f"[dependencies]\n{dep}")
        self.append("rust/guardrails.toml", policy_entry("eng", "core"))
        self.lock()
        self.ok(self.CHECK)

    def test_dependencys_dev_dependency_not_in_graph(self):
        # An sdk crate with a rand dev-dependency: the sdk crate itself
        # is rejected (sdk is deterministic), but a game crate depending
        # on it does not resolve rand and is not blamed. The sdk
        # crate's normal dependency counts for the game crate too.
        dep = self.stand_in("rand")
        self.add_crate("kit", f"[dev-dependencies]\n{dep}")
        self.append("rust/guardrails.toml", policy_entry("kit", "sdk"))
        self.tiered("g1-shared", "game", ["kit"], game="g1", side="shared")
        self.lock()
        self.rejected(r"kit: resolves rand 0\.0\.0 \(dev\)", self.CHECK)
        self.assertNotRegex(self.errors(self.CHECK), "g1-shared")
        self.replace("rust/kit/Cargo.toml", "[dev-dependencies]", "[dependencies]")
        self.lock()
        self.rejected(r"g1-shared: resolves rand 0\.0\.0 \(normal\)", self.CHECK)

    def test_own_dev_dependency_rejected(self):
        # Seeded fault: the game crate's own rand dev-dependency, beside
        # an sdk dependency.
        self.tiered("kit", "sdk")
        self.tiered("g1-shared", "game", ["kit"], game="g1", side="shared")
        self.append("rust/g1-shared/Cargo.toml",
                    f"[dev-dependencies]\n{self.stand_in('rand')}")
        self.lock()
        self.rejected(r"g1-shared: resolves rand 0\.0\.0 \(dev\)", self.CHECK)

    def test_patterns_match_like_banned(self):
        # Seeded fault: a wildcard pattern (rayon-*) and _/- folding
        # (web_time against web-time).
        for name in ("rayon-core", "web_time"):
            with self.subTest(name):
                self.setUp()
                dep = self.stand_in(name)
                self.add_crate("cube", f"[dependencies]\n{dep}")
                self.append("rust/guardrails.toml", policy_entry(
                    "cube", "game", game="cube", side="shared"))
                self.lock()
                self.rejected(f"cube: resolves {name} .*by '", self.CHECK)

    def test_extern_crate_std_rejected(self):
        # Seeded fault: no_std plus alloc only; extern crate std in a
        # contracts module.
        self.tiered("traits", "contracts", lib=SYSTEM + "mod m;\n")
        self.write("rust/traits/src/m.rs", "extern crate alloc;\nextern crate std;\n")
        self.lock()
        self.rejected("traits/src/m.rs:2: extern crate std", self.CHECK)
        self.write("rust/traits/src/m.rs", "extern crate alloc;\n")
        self.ok(self.CHECK)

    def test_sdk_tier_is_deterministic(self):
        # Seeded faults on an sdk crate: an immutable static, a root
        # without #![no_std], std = true, and a nondeterministic
        # normal dependency. Each is rejected as for contracts and game.
        self.tiered("kit", "sdk", lib=SYSTEM + "static N: u8 = 0;\n")
        self.lock()
        self.rejected("kit/src/lib.rs:3: static", self.CHECK)
        self.setUp()
        self.tiered("kit", "sdk", lib="#![forbid(unsafe_code)]\n")
        self.lock()
        self.rejected("kit/src/lib.rs: needs an unconditional #!\\[no_std\\]", self.CHECK)
        self.setUp()
        self.tiered("kit", "sdk", std=True)
        self.lock()
        self.rejected("kit: std = true, but tier sdk is deterministic", self.CHECK)
        self.setUp()
        self.add_crate("kit", f"[dependencies]\n{self.stand_in('getrandom')}")
        self.append("rust/guardrails.toml", policy_entry("kit", "sdk"))
        self.lock()
        self.rejected("kit: resolves getrandom 0.0.0", self.CHECK)

    def test_foundation_tier_is_deterministic(self):
        # Seeded faults on a foundation crate: an immutable static, a
        # root without #![no_std], a root without
        # #![forbid(unsafe_code)], std = true, unsafe = true, extern
        # crate std, and a nondeterministic dev-dependency. Each is
        # rejected as for contracts, sdk and game.
        self.tiered("num", "foundation", lib=SYSTEM + "static N: u8 = 0;\n")
        self.lock()
        self.rejected("num/src/lib.rs:3: static", self.CHECK)
        self.setUp()
        self.tiered("num", "foundation", lib="#![forbid(unsafe_code)]\n")
        self.lock()
        self.rejected("num/src/lib.rs: needs an unconditional #!\\[no_std\\]", self.CHECK)
        self.setUp()
        self.tiered("num", "foundation", lib="#![no_std]\n")
        self.lock()
        self.rejected("num/src/lib.rs: needs an unconditional "
                      "#!\\[forbid\\(unsafe_code\\)\\]", self.CHECK)
        for flag in ("std", "unsafe"):
            with self.subTest(flag):
                self.setUp()
                self.tiered("num", "foundation", **{flag: True})
                self.lock()
                self.rejected(f"num: {flag} = true, but tier foundation is deterministic",
                              self.CHECK)
        self.setUp()
        self.tiered("num", "foundation", lib=SYSTEM + "extern crate std;\n")
        self.lock()
        self.rejected("num/src/lib.rs:3: extern crate std", self.CHECK)
        self.setUp()
        self.add_crate("num", f"[dev-dependencies]\n{self.stand_in('getrandom')}")
        self.append("rust/guardrails.toml", policy_entry("num", "foundation"))
        self.lock()
        self.rejected(r"num: resolves getrandom 0\.0\.0 \(dev\)", self.CHECK)

    def test_statics_in_tests_do_not_count(self):
        self.tiered("cube", "game", game="cube", side="shared")
        self.write("rust/cube/tests/t.rs", "static N: u8 = 0;\n")
        self.lock()
        self.ok(self.CHECK)


class ProductHarnessArtifacts(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        self.repo = g.Repo(ROOT)

    def test_harness_marker_rejected(self):
        wasm = self.dir / "host_web.wasm"
        wasm.write_bytes(b"\0asm\1\0\0\0 clean module")
        self.assertEqual(g.check_product_harness_absent(self.repo, wasm)[0], [])
        for marker in g.HARNESS_MARKERS:
            with self.subTest(marker=marker):
                wasm.write_bytes(b"\0asm\1\0\0\0 ..." + marker + b"...")
                errors = g.check_product_harness_absent(self.repo, wasm)[0]
                self.assertEqual(len(errors), 1)
                self.assertIn(marker.decode(), errors[0])

    def test_product_page_hooks_rejected(self):
        page = self.dir / "raw.html"
        self.assertRegex(g.check_product_page(self.repo, page)[0][0], "missing")
        page.write_text((ROOT / "web/raw.html").read_text())
        self.assertEqual(g.check_product_page(self.repo, page)[0], [])
        debug = (ROOT / "web/raw-debug.html").read_text()
        page.write_text(debug)
        errors = g.check_product_page(self.repo, page)[0]
        # queueCommand lives in the debug worker, tested below.
        for needle in ("URLSearchParams", "__rawHost", "__rageShake", "capture.js", "harness"):
            self.assertTrue(any(needle in e for e in errors), (needle, errors))

    def test_product_worker_hooks_rejected(self):
        page = self.dir / "raw.html"
        page.write_text((ROOT / "web/raw.html").read_text())
        for name in ("engine-worker.js", "engine-worker-core.js", "engine-client.js"):
            (self.dir / name).write_text((ROOT / "web" / name).read_text())
        self.assertEqual(g.check_product_page(self.repo, page)[0], [])
        (self.dir / "engine-worker.js").write_text(
            (ROOT / "web/engine-worker-debug.js").read_text())
        errors = g.check_product_page(self.repo, page)[0]
        for needle in ("queueCommand", "harness", "jank.js", "capture.js"):
            self.assertTrue(any("engine-worker.js" in e and needle in e for e in errors), (needle, errors))

    def test_product_jank_and_capture_files_rejected(self):
        page = self.dir / "raw.html"
        page.write_text((ROOT / "web/raw.html").read_text())
        for name in g.FORBIDDEN_PRODUCT_FILES:
            with self.subTest(name=name):
                extra = self.dir / name
                extra.write_text("// debug only\n")
                errors = g.check_product_page(self.repo, page)[0]
                self.assertTrue(any(name in e for e in errors), (name, errors))
                extra.unlink()
