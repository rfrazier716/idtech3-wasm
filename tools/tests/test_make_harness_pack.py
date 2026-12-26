import hashlib
import importlib.util
import pathlib
import tempfile
import time
import unittest
import zipfile

ROOT = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location(
    "make_harness_pack", ROOT / "tools" / "make-harness-pack.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)


class WritePackDeterminism(unittest.TestCase):
    def test_rebuild_is_byte_identical(self):
        entries = [("a.txt", b"alpha"), ("dir/b.txt", b"beta" * 100)]
        with tempfile.TemporaryDirectory() as td:
            hashes = []
            for i in range(2):
                out = pathlib.Path(td) / f"pack{i}.pk3"
                mod.write_pack(out, entries)
                hashes.append(hashlib.sha256(out.read_bytes()).hexdigest())
                if i == 0:
                    time.sleep(2.1)  # cross a zip timestamp tick
            self.assertEqual(hashes[0], hashes[1])

    def test_entry_timestamps_are_fixed(self):
        with tempfile.TemporaryDirectory() as td:
            out = pathlib.Path(td) / "pack.pk3"
            mod.write_pack(out, [("a.txt", b"alpha")])
            with zipfile.ZipFile(out) as z:
                self.assertEqual(z.infolist()[0].date_time,
                                 (1980, 1, 1, 0, 0, 0))


if __name__ == "__main__":
    unittest.main()
