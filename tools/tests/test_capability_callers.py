"""tools/check-capability-callers.py: every contract capability
method has an adapter or proof caller (#127). Seeded faults: an
uncalled method, a call only from tests, a call from the wrong side,
and a method injected into a copy of the real contracts."""
import contextlib
import importlib.util
import io
import shutil
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "capability_callers", ROOT / "tools/check-capability-callers.py")
cc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cc)

CLIENT = """
pub struct ClientCtx;
impl ClientCtx {
    pub fn scene(&mut self) -> &mut dyn Scene {
        todo!()
    }
    pub fn commands(&mut self) -> &mut dyn ClientCommands {
        todo!()
    }
}
/// Caller: adapter.
pub trait Scene {
    fn clear(&mut self);
    fn render(&mut self, view: &View) -> Result<(), GameFault>;
}
pub trait ClientCommands {
    fn argc(&self) -> usize;
}
"""

SERVER = """
pub struct ServerCtx;
impl ServerCtx {
    pub fn world(&mut self) -> &mut dyn World {
        todo!()
    }
    pub fn commands(&mut self) -> &mut dyn Commands {
        todo!()
    }
}
pub trait World {
    fn link(&mut self, n: i32);
}
pub trait Commands {
    fn argc(&self) -> usize;
}
"""

CGAME = """
fn decode(d: &mut Dispatch) {
    d.ctx().scene().clear();
    self.ctx()
        .scene()
        .render(&view)?;
    let n = self.ctx().commands().argc();
}
"""

QAGAME = """
fn dispatch() {
    self.with(guest, |scope| scope.argc());
}
"""

PROOF_SERVER = """
fn spawn(ctx: &mut ServerCtx) {
    ctx.world().link(1);
}
"""


class CapabilityCallers(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root)
        self.write("rust/contracts/src/client.rs", CLIENT)
        self.write("rust/contracts/src/server.rs", SERVER)
        self.write("rust/runtime/src/client_game/cgame.rs", CGAME)
        self.write("rust/runtime/src/qagame/dispatch.rs", QAGAME)
        self.write("rust/pushcube-server/src/lib.rs", PROOF_SERVER)

    def write(self, rel, text):
        path = self.root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def run_check(self, root=None):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = cc.main(["--root", str(root or self.root)])
        return code, out.getvalue()

    def test_clean_tree_passes(self):
        code, out = self.run_check()
        self.assertEqual(code, 0, out)
        self.assertIn("5 methods over 4 capability traits", out)

    def test_seeded_uncalled_method_fails_and_is_named(self):
        self.write("rust/contracts/src/client.rs", CLIENT.replace(
            "fn clear(&mut self);",
            "fn clear(&mut self);\n    fn add_light(&mut self, r: f32);"))
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("Scene::add_light (rust/contracts/src/client.rs)", out)
        self.assertNotIn("Scene::clear", out)

    def test_calls_from_test_modules_do_not_count(self):
        self.write("rust/runtime/src/client_game/cgame.rs", CGAME.replace(
            "d.ctx().scene().clear();", "") + """
#[cfg(test)]
mod tests {
    fn t() { ctx.scene().clear(); }
}
""")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("Scene::clear", out)

    def test_test_module_with_intervening_attribute_is_cut(self):
        # cgame.rs shape: #[allow(...)] between #[cfg(test)] and mod.
        self.write("rust/runtime/src/client_game/cgame.rs",
                   CGAME.replace("d.ctx().scene().clear();", "") + """
#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    fn t() { ctx.scene().clear(); }
}
""")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("Scene::clear", out)

    def test_cfg_all_test_module_is_cut(self):
        self.write("rust/runtime/src/client_game/cgame.rs",
                   CGAME.replace("d.ctx().scene().clear();", "") + """
#[cfg(all(test, feature = "x"))]
mod tests {
    fn t() { ctx.scene().clear(); }
}
""")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("Scene::clear", out)

    def test_line_broken_local_receiver_counts(self):
        # guestio.rs shape: `cvars\n    .read(`.
        self.write("rust/runtime/src/client_game/cgame.rs",
                   CGAME.replace("d.ctx().scene().clear();",
                                 "let scene = d.ctx().scene();\n"
                                 "    scene\n        .clear();"))
        code, out = self.run_check()
        self.assertEqual(code, 0, out)

    def test_calls_in_comments_do_not_count(self):
        self.write("rust/pushcube-server/src/lib.rs",
                   "// ctx.world().link(1);\n")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("World::link", out)

    def test_a_client_call_does_not_cover_the_server_trait(self):
        # `.commands().argc()` in the cgame adapter is ClientCommands;
        # the server Commands::argc needs a server-side caller.
        self.write("rust/runtime/src/qagame/dispatch.rs", "fn d() {}\n")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("Commands::argc (rust/contracts/src/server.rs)", out)
        self.assertNotIn("ClientCommands::argc", out)

    def test_real_tree_passes_and_a_seeded_method_fails(self):
        code, out = self.run_check(ROOT)
        self.assertEqual(code, 0, out)
        for rel in ("rust/contracts/src", "rust/runtime/src/client_game",
                    "rust/runtime/src/qagame", "rust/pushcube-client/src",
                    "rust/pushcube-server/src"):
            shutil.copytree(ROOT / rel, self.root / "real" / rel)
        client = self.root / "real/rust/contracts/src/client.rs"
        text = client.read_text()
        anchor = "pub trait Scene {"
        self.assertIn(anchor, text)
        client.write_text(text.replace(
            anchor, anchor + "\n    fn seeded_uncalled(&mut self);", 1))
        code, out = self.run_check(self.root / "real")
        self.assertEqual(code, 1, out)
        self.assertIn("Scene::seeded_uncalled", out)

    def test_missing_contracts_fail_loudly(self):
        code, out = self.run_check(self.root / "nowhere")
        self.assertEqual(code, 1, out)
        self.assertIn("no capability traits found", out)


if __name__ == "__main__":
    unittest.main()
