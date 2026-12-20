"""Game directories and pk3 files to look things up in, made from a seed."""
import io
import random
import struct
import warnings
import zipfile
from pathlib import Path

DIRECTORIES = ["", "maps/", "scripts/", "models/players/sarge/", "models/players/sarge/extra/",
               "models/playersx/", "textures/base_wall/", "sound/misc/", "levelshots/", "vm/",
               "a/b/c/d/e/"]
EXTENSIONS = [".bsp", ".shader", ".txt", ".cfg", ".arena", ".bot", ".menu", ".tga", ".wav",
              ".config", ".dat", ".game", ".dm_68", ".dm_71", ".dm_99", "", ".tar.gz"]


class Unseekable(io.RawIOBase):
    """Makes zipfile put sizes and checksums behind the data."""

    def __init__(self, out):
        self.out = out

    def writable(self):
        return True

    def write(self, data):
        return self.out.write(data)


def content(rng):
    size = rng.choice([0, 1, 3, 100, 5000, 16384, 32768, 40000, 70000, 180000])
    size = max(0, size + rng.randrange(-2, 3)) if size else 0
    if rng.random() < 0.3:
        return rng.randbytes(size)
    words = [rng.randbytes(rng.randrange(1, 9)) for _ in range(40)]
    return b"".join(rng.choice(words) for _ in range(size // 4 + 1))[:size]


def names(rng, count):
    stems = ["q3dm1", "Pak", "default", "oa_dm6", "base[1]", "long" * 14, "x-y", "caf\u00e9", "a.b"]
    return [rng.choice(DIRECTORIES) + rng.choice(stems) + str(rng.randrange(4))
            + rng.choice(EXTENSIONS) for _ in range(count)]


def pack(rng, files, *, prefix=b"", comment=b"", streamed=False):
    raw = io.BytesIO()
    raw.write(prefix)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")  # repeated names are on purpose
        with zipfile.ZipFile(Unseekable(raw) if streamed else raw, "w") as z:
            for name, data in files:
                info = zipfile.ZipInfo(name)
                info.compress_type = rng.choice([zipfile.ZIP_STORED] + 3 * [zipfile.ZIP_DEFLATED])
                info.extra = b"" if rng.random() < 0.7 else struct.pack("<HH3s", 0x7777, 3, b"abc")
                z.writestr(info, data, compresslevel=rng.choice([1, 6, 9]))
            z.comment = comment
    if prefix and not streamed:
        # zipfile counts the prefix in its offsets; other tools do not
        data = bytearray(raw.getvalue())
        end = data.rfind(b"PK\5\6")
        size, at = struct.unpack_from("<II", data, end + 12)
        struct.pack_into("<I", data, end + 16, at - len(prefix))
        while data[at:at + 4] == b"PK\1\2":
            (offset,) = struct.unpack_from("<I", data, at + 42)
            struct.pack_into("<I", data, at + 42, offset - len(prefix))
            at += 46 + sum(struct.unpack_from("<HHH", data, at + 28))
        return bytes(data)
    return raw.getvalue()


def has_huge_entry(data, at):
    """Whether an entry's size is negative for C, which then loses a handle
    each time the file is opened. Rust does not find such entries."""
    while data[at:at + 4] == b"PK\1\2":
        size, name, extra, comment = struct.unpack_from("<I3H", data, at + 24)
        if size >= 1 << 31:
            return True
        at += 46 + name + extra + comment
    return False


def damaged(rng, whole):
    """(name, pk3) with something wrong in the directory, headers or data."""
    end = whole.rfind(b"PK\5\6")
    directory = struct.unpack_from("<I", whole, end + 16)[0]
    yield "cut", whole[:len(whole) * 2 // 3]
    yield "no-end", whole[:end]
    yield "half-end", whole[:end + 12]
    yield "only-end", whole[end:end + 4] + bytes(18)
    yield "nothing", b""
    yield "tiny", b"PK"
    yield "text", b"This is not a pk3.\n" * 50
    yield "two-ends", whole + whole[end:]
    yield "long-comment", whole + bytes(70000)
    yield "comment", whole + bytes(60000)
    for field in (4, 6, 8, 10, 12, 16):
        data = bytearray(whole)
        data[end + field] ^= 1
        yield f"end-{field}", bytes(data)
    for part, first, last in (("data", 0, directory), ("directory", directory, end)):
        for i in range(60 if part == "data" else 25):
            data = None
            while data is None or has_huge_entry(data, directory):
                data = bytearray(whole)
                for _ in range(rng.choice([1, 1, 3])):
                    data[rng.randrange(first, last)] ^= 1 << rng.randrange(8)
            yield f"{part}-{i}", bytes(data)


def write(path: Path, data: bytes):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def variants(rng, name):
    yield name
    yield name.upper() if name.isascii() else name
    yield name.replace("/", "\\")
    yield rng.choice(["/", "\\", "//"]) + name
    yield name + rng.choice(["x", "/", ".tga"])


def generate(root: Path, seed: int):
    """Writes everything below `root`, and the lists that driver.c reads."""
    rng = random.Random(seed)
    asked = set()

    def game(where, packs, loose, modules=()):
        shared = names(rng, 25)
        for at, name in enumerate(packs):
            own = names(rng, 12) + rng.sample(shared, 12)
            own += [f"vm/{m}.qvm" for m in modules if rng.random() < 0.6]
            own += rng.choices(own, k=2)        # twice in one pack
            own += [rng.choice(own).replace("/", "\\"), "models/players/sarge/", "scripts/"]
            own += ["q3config.cfg", "autoexec.cfg", "q3key", "Maps/MiXed.BSP"]
            rng.shuffle(own)
            asked.update(own)
            write(where / name, pack(
                rng, [(n, b"" if n.endswith("/") else content(rng)) for n in own],
                prefix=rng.randbytes(300) if at % 4 == 1 else b"",
                comment=b"made for a test" if at % 4 == 2 else b"", streamed=at % 4 == 3))
        for name in [*rng.sample(shared, loose), "default.cfg", "q3config.cfg", "autoexec.cfg"]:
            if not name.endswith("/") and not (where / name).is_dir():
                asked.add(name)
                write(where / name, content(rng))

    tree = root / "tree"
    base = ["pak0.pk3", "PAK1.pk3", "pak10.pk3", "pak2.pk3", "pak_a.pk3", "pakB.pk3",
            "paka.PK3", "\u00e9.pk3", "z.pk3", "pak-1.pk3"]
    game(tree / "install/base", base, 8, ["qagame", "cgame", "ui"])
    game(tree / "home/base", ["pak3.pk3", "pak0.pk3"], 6, ["cgame", "ui"])
    game(tree / "install/mod", ["pak0.pk3", "mod1.pk3"], 5, ["qagame", "cgame"])
    game(tree / "home/mod", [], 3)
    game(tree / "install/other", ["other.pk3"], 2, ["ui"])
    for unpacked in ("pak5.pk3dir", "Pak1.pk3dir", "plain"):
        game(tree / "install/base" / unpacked, [], 4)
        write(tree / "install/base" / unpacked / "vm/ui.qvm", content(rng))
    write(tree / "install/base/not-a-pack.pk3", b"PK\3\4 but nothing else")
    write(tree / "install/base/empty.pk3", pack(rng, []))
    write(tree / "install/mod/description.txt", b"A mod")
    for dll in ("cgame", "ui"):
        for extension in (".so", "wasm32.so", ".wasm", "wasm32.wasm"):
            write(tree / "home/mod" / (dll + extension), b"not a library")

    # Each damaged pack is alone in its game directory.
    files = [(n, content(rng)) for n in names(rng, 8)]
    for name, data in damaged(rng, pack(rng, files)):
        write(root / "damaged" / name / "base" / "pak.pk3", data)
        write(root / "damaged" / name / "base" / "default.cfg", b"//")
    (root / "damaged.txt").write_text("".join(
        f"{d}\n" for d in sorted(p.name for p in (root / "damaged").iterdir())))
    (root / "damaged-names.txt").write_bytes("".join(f"{n}\n" for n, _ in files).encode())

    lines = [v for name in sorted(asked) for v in variants(rng, name)]
    lines += names(rng, 60) + ["../base/default.cfg", "maps/../default.cfg", "a::b", "/", "\\",
                               ".", "..", "maps", "x" * 300, "q3keys/x"]
    (root / "names.txt").write_bytes("".join(f"{n}\n" for n in lines if n).encode())

    alphabet = "**??[]-a/b.0123pqsmdx\\"
    patterns = ["*", "", "*.bsp", "maps/*", "*q3dm?.*", "[a-m]*", "*[0-2].tga", "[[a]*", "[]]x",
                "models\\players*", "*/sarge/*", "?????????", "[", "[a", "*long*3.bsp"]
    patterns += ["".join(rng.choices(alphabet, k=rng.randrange(1, 9))) for _ in range(250)]
    (root / "patterns.txt").write_text("".join(f"{p}\n" for p in patterns if p))
