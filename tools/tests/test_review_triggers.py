"""Every review trigger must fire on a seeded symptom and stay quiet on
idiomatic code.

  python3 -m unittest discover tools/tests -v
"""
import contextlib
import importlib.util
import io
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "review_triggers", ROOT / "tools/check-review-triggers.py")
t = importlib.util.module_from_spec(spec)
spec.loader.exec_module(t)

C_TRACE = """
/* void CM_Commented( void ) { */
static __attribute__ ((format (printf, 1, 2))) void QDECL CM_Warn( const char *f, ... ) {
}
void CM_BoxTrace( trace_t *results, const vec3_t start,
                  int brushmask ) {
\tif ( results ) {
\t}
}
int CM_PointContents( const vec3_t p ) { return 0; }
void CM_OnlyDeclared( void );
"""
CLEAN = """
//! fn box_trace() in a comment, "[u8; MAX_X]" too.
pub struct Trace { pub fraction: f32 }
pub struct World { planes: Vec<Plane>, lanes: [f32; 4] }
impl World {
    pub fn new(planes: Vec<Plane>) -> Self { todo!() }
    pub fn sweep(&self, hull: &Hull, path: Segment) -> Option<Trace> { None }
    pub fn insert(&mut self, plane: Plane) -> Result<(), WorldError> { Ok(()) }
    pub fn plane_count(&self) -> usize {
        if self.planes.is_empty() { return 0; }
        self.planes.len()
    }
    pub fn encoded_len(kind: Kind) -> usize { match kind { Kind::A => 0, Kind::B => 1 } }
    fn map<F: Fn(i32) -> i32>(&self, f: F) -> i32 where F: Copy { f(1) }
    fn parse(reader: &mut Reader) -> Result<Plane, WorldError> { todo!() }
    fn report(&self, log: &mut dyn Log) { log.line("x"); }
}
impl fmt::Debug for World {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) }
}
#[cfg(test)]
mod tests {
    #[test]
    fn box_trace() { let x = [0; MAX_TRACES]; }
    fn cm_point_contents(out: &mut i32) -> i32 { -1 }
}
"""


class Triggers(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.write("engine/code/qcommon/cm_trace.c", C_TRACE)
        # A guest module is not a reference.
        self.write("engine/code/cgame/cg_main.c", "void CG_Sweep( void ) {\n}\n")

    def write(self, file, text):
        path = self.root / file
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
        return str(path)

    def run_main(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = t.main(["--root", str(self.root), *args])
        return code, out.getvalue()

    def check(self, text, file="rust/collision/src/world.rs", *args):
        """(trigger, text) of the findings for one file."""
        path = self.write(file, text)
        code, out = self.run_main(path, *args)
        found = [line.split(None, 2)[1:] for line in out.splitlines()
                 if line.startswith("REVIEW")]
        self.assertEqual(code, 1 if found else 0, out)
        return found

    def fires(self, trigger, text, **kw):
        with self.subTest(text):
            self.assertEqual([f[0] for f in self.check(text, **kw)], [trigger])

    def quiet(self, text, **kw):
        with self.subTest(text):
            self.assertEqual(self.check(text, **kw), [])

    def test_clean_code(self):
        self.quiet(CLEAN)

    def test_names(self):
        self.fires("names", "pub fn box_trace() {}")
        self.fires("names", "pub fn cm_box_trace() {}")
        self.fires("names", "#[allow(non_snake_case)] fn CM_PointContents() {}")
        self.fires("names", "fn warn() {}")
        for name in ("commented", "only_declared", "sweep"):
            self.quiet(f"fn {name}() {{}}")

    def test_threshold_is_more_than_ten_percent(self):
        others = "".join(f"fn other_{i}() {{}}\n" for i in range(9))
        self.quiet(others + "fn box_trace() {}")
        self.fires("names", others.replace("fn other_8() {}\n", "") + "fn box_trace() {}")
        # Conventional names and tests do not dilute.
        self.fires("names", others.replace("other_8", "new") + "fn box_trace() {}"
                   "#[cfg(test)] mod tests { fn a() {} fn b() {} }")

    def test_another_crate_does_not_dilute(self):
        a = self.write("rust/collision/src/world.rs", "fn box_trace() {}")
        b = self.write("rust/vfs/src/search.rs",
                       "".join(f"fn other_{i}() {{}}\n" for i in range(50)))
        code, out = self.run_main(a, b)
        self.assertEqual(code, 1)
        self.assertIn("REVIEW names  rust/collision: 1 of 1", out)

    def test_explicit_reference(self):
        ref = self.write("elsewhere/mix.c", "int S_PaintChannels( int end ) {\n}\n")
        self.assertEqual(self.check("fn box_trace() {}", "rust/audio/src/a.rs",
                                    "--c-ref", ref), [])
        self.assertEqual([f[0] for f in self.check(
            "fn paint_channels() {}", "rust/audio/src/a.rs", "--c-ref", ref)], ["names"])

    def test_reference_without_functions_is_an_error(self):
        path = self.write("rust/audio/src/a.rs", "fn f() {}")
        for ref in (self.write("elsewhere/empty.c", "int x;\n"), "/nonexistent.c"):
            self.assertEqual(self.run_main(path, "--c-ref", ref)[0], 2)

    def test_file_name(self):
        for file in ("rust/collision/src/cm_trace.rs", "rust/collision/src/cmtrace.rs",
                     "rust/collision/src/cm_trace/mod.rs"):
            self.fires("file", "", file=file)
        self.write("engine/code/sys/main.c", "")
        for file in ("rust/collision/src/trace.rs", "rust/host-native/src/main.rs"):
            self.quiet("", file=file)

    def test_integer_status(self):
        for text in (
                "fn load() -> i32 { if bad() { return -1; } 0 }",
                "fn load() -> i32 { if bad() { -1 } else { size() } }",
                "fn load() -> u32 { if bad() { return 1; } 0 }",
                "fn load() -> c_int { if bad() { return ERR_DROP; } ERR_NONE }",
                "fn load() -> Result<(), i32> { todo!() }",
                "fn load() -> Result<Vec<u8>, core::ffi::c_int> { todo!() }"):
            self.fires("status", text)
        for text in ("fn dot(a: i32, b: i32) -> i32 { a * b }",
                     "fn load() -> Result<i32, LoadError> { Ok(-1) }",
                     "fn load() -> fmt::Result { Ok(()) }",
                     "fn load() -> [i32; 2] { [0, -1] }"):
            self.quiet(text)

    def test_output_parameters(self):
        for text in (
                "fn size(&self, count: &mut usize) -> Option<u8> { None }",
                "fn find<'a>(hit: &'a mut Option<Hit>) -> Result<(), E> { Ok(()) }",
                "fn sweep(result: &mut Trace) -> Result<(), E> { Ok(()) }",
                "fn sweep(&self, t: &mut Trace) {}",
                "fn sweep(&self, t: &mut Trace) -> bool { true }",
                "fn sweep(t: *mut Trace) -> Option<u8> { None }"):
            self.fires("output", text)

    def test_max_arrays(self):
        for text in ("struct S { a: [Client; MAX_CLIENTS] }",
                     "struct S { a: [u8; MAX_CLIENTS as usize * 2] }",
                     "static A: [u8; abi::MAX_CLIENTS] = B;",
                     "fn f() { let a = vec![0; MAX_CLIENTS]; }",
                     "struct S { a: ArrayVec<Client, MAX_CLIENTS> }"):
            self.fires("max", text)
        self.quiet("const MAX_PACKET: usize = 1400; fn f(n: usize) -> bool { n > MAX_PACKET }")

    def test_abi_and_binder_may_have_c_shapes(self):
        shapes = ("struct S { a: [u8; MAX_X] }\n"
                  "fn raw(out: *mut i32) -> i32 { if a() { return -1; } 0 }")
        self.assertEqual({f[0] for f in self.check(shapes)}, {"status", "output", "max"})
        for file in ("rust/abi/src/a.rs", "binder/src/a.rs"):
            self.quiet(shapes, file=file)
            self.fires("names", "fn box_trace() {}", file=file)

    def test_unreadable_input_is_an_error(self):
        for text in ("fn f( {", "fn f", 'r#"'):
            self.assertEqual(self.run_main(self.write("rust/a/src/a.rs", text))[0], 2)
        self.assertEqual(self.run_main(str(self.root / "missing.rs"))[0], 2)

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
                       cwd=self.root, check=True, capture_output=True)

    def test_range_judges_only_what_it_adds(self):
        old = "fn box_trace() {}\n" + "\n" * 5
        self.git("init", "-q")
        self.write("rust/collision/src/world.rs", old)
        self.git("add", "."), self.git("commit", "-qm", "1")
        self.assertEqual(self.run_main()[0], 1)

        self.write("rust/collision/src/world.rs", old + "fn sweep() {}\n")
        self.git("commit", "-qam", "2")
        self.assertEqual(self.run_main("--range", "HEAD~1..HEAD")[0], 0)

        bad = "fn size(\n    &self,\n    n: &mut u32,\n) {}\nstruct S([u8; MAX_X]);\n"
        self.write("rust/collision/src/world.rs", old + "fn sweep() {}\n" + bad)
        self.write("rust/collision/src/cm_trace.rs", "")
        self.assertEqual(self.run_main("--range", "HEAD~1..HEAD")[0], 0)
        code, out = self.run_main("--range", "HEAD")
        self.assertEqual(code, 1)
        for part in ("REVIEW output", "REVIEW max", "REVIEW file"):
            self.assertIn(part, out)
        self.assertNotIn("box_trace", out)

        self.git("add", "."), self.git("commit", "-qm", "3")
        self.assertEqual(self.run_main("--range", "HEAD~1...HEAD")[0], 1)
        self.assertEqual(self.run_main("--range", "nonsense")[0], 2)

    def test_empty_range_says_so(self):
        self.git("init", "-q"), self.git("add", "."), self.git("commit", "-qm", "1")
        code, out = self.run_main("--range", "HEAD")
        self.assertEqual(code, 0)
        self.assertIn("nothing checked", out)


class RealSources(unittest.TestCase):
    def test_engine_functions_are_found(self):
        names = set(t.c_names(t.c_files(ROOT, [])).values())
        self.assertLessEqual({"VM_CallInterpreted", "Huff_addRef", "COM_ParseExt",
                              "CM_BoxTrace", "SV_LinkEntity", "FS_Read"}, names)


if __name__ == "__main__":
    unittest.main()
