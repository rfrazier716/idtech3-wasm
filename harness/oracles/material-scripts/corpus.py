"""Sets of material scripts: generated ones, and those of the build's packs."""
import random
import re
import zipfile
from pathlib import Path

NAMES = ["textures/base/wall", "Textures/Base/Wall", "textures/base/wall.tga", "gfx/2d/a", "GFX/2D/A",
         "gfx\\2d\\a", "sun", "SUN", "flareShader", "a//b", "a/*b", "x", '"two words"', '"Two Words"',
         '"sun"', '"caf\xe9"', "caf\xe9 x", "n" * 63, "n" * 64, "n" * 80, "{", "}", "a{", '""', "s'un",
         'q"uote', "long" * 300]
LOOKUPS = [*(n.strip('"') for n in NAMES if len(n) < 64), "", "su", "sunn", "b", "two", "words", "map",
           "$lightmap", "textures", "caf", "n" * 62, "A//B", "q", "0"]
WORDS = ["map", "$lightmap", "textures/base/wall.tga", "blendfunc", "add", "rgbGen", "wave", "0.5",
         '"quoted text"', '"{"', '"}"', '"// no comment"', '"/* none */"', "surfaceparm", "x/*in*/y",
         "end//not", "sort", '"two\nlines"', "q\"x"]
GAPS = [" ", "\n", "\t", "\r\n", "  \t ", "\n\n\n", " \n\t", "\x01", "\xa0", "\x0b"]
COMMENTS = ["// a line\n", "// sun { }\n", "/* block */", "/* two\nlines */", "/*/ odd */", "//\n",
            "/* sun { } */", "/**/", "// it's \"odd\n"]
ODDITIES = ["{", "}", '"', "/*", "*/", "//", "\0", '""', "\n", "\r", "/", "*", "\x7f", "\xff"]


PIECE = re.compile(r"""[\x00-\x20\x80-\xff]+ | //[^\n]* | /\*(?:.*?\*/|.*) | "[^"]*" |
                       [^\x00-\x20\x80-\xff"][^\x00-\x20\x80-\xff]*""", re.S | re.X)


def in_quotes(text: str) -> bool:
    """Whether a quote is open at the end."""
    at = 0
    while at < len(text):
        piece = PIECE.match(text, at)
        if not piece:
            return True
        at = piece.end()
    return False


def gap(rng: random.Random) -> str:
    text = rng.choice(GAPS) if rng.random() < 0.3 else rng.choice(" \n")
    if rng.random() < 0.12:
        text += rng.choice(COMMENTS) + rng.choice(["", " ", "\n"])
    return text


def block(rng: random.Random, depth: int) -> str:
    out = "{" + gap(rng)
    for _ in range(rng.randrange(5)):
        if depth < 3 and rng.random() < 0.3:
            out += block(rng, depth + 1)
        else:
            out += rng.choice(WORDS)
        out += gap(rng)
    return out + "}"


def script(rng: random.Random) -> str:
    out = gap(rng) if rng.random() < 0.5 else ""
    for _ in range(rng.randrange(1, 7)):
        # mostly ordinary names, or nearly every script would be refused
        name = rng.choice(NAMES[:16]) if rng.random() < 0.9 else rng.choice(NAMES)
        out += name + gap(rng) + block(rng, 0) + gap(rng)
    if rng.random() < 0.15:
        out += rng.choice(COMMENTS + ["/* open", "// end", '"', "\0 sun { }", '"" x {'])
    for _ in range(rng.choice([0, 0, 0, 1, 1, 2])):
        at = rng.randrange(len(out) + 1)
        out = out[:at] + rng.choice(ODDITIES) + out[at + rng.randrange(2):]
    # README.md, "Where Rust differs on purpose"
    text, nul, rest = out.partition("\0")
    return text + rest.replace("\0", "") if nul and in_quotes(text) else out


def write(directory: Path, files: list[str], contents: dict[str, bytes], names: list[str]) -> None:
    (directory / "scripts").mkdir(parents=True)
    for name, data in contents.items():
        (directory / "scripts" / name).write_bytes(data)
    (directory / "files").write_text("".join(f"{name}\n" for name in files))
    (directory / "names").write_bytes("".join(f"{name}\n" for name in names).encode("latin-1"))


def generated(out: Path, seed: int, count: int) -> list[str]:
    rng = random.Random(seed)
    sets = []
    for i in range(count):
        files = [f"s{k}.shader" for k in range(rng.randrange(1, 6))]
        contents = {}
        for name in files:
            contents[name] = script(rng).encode("latin-1")
            if rng.random() < 0.1:
                contents[name.replace(".shader", ".mtr")] = rng.choice(
                    [b"", script(rng).encode("latin-1")])
        if i % 100 == 99:
            del contents[files[-1]]
        elif i % 100 == 49:
            contents[files[0]] = b""
        write(out / f"synth{i}", files, contents, LOOKUPS)
        sets.append(f"synth{i}")
    return sets


def from_packs(out: Path, dist: Path) -> list[str]:
    """One set for each pack with scripts, and one for all together."""
    everything, sets = {}, []
    for pack in sorted((dist / "baseoa").glob("*.pk3")):
        with zipfile.ZipFile(pack) as archive:
            found = {Path(n).name: archive.read(n) for n in archive.namelist()
                     if re.fullmatch(r"scripts/[^/]+\.(shader|mtr)", n, re.I)}
        everything.update(found)
        if found:
            sets.append((f"build-{pack.stem}", found))
    if len(sets) > 1:
        sets.append(("build-all", everything))
    for name, contents in sets:
        text = "\n".join(data.decode("latin-1") for data in contents.values())
        names = sorted(set(re.findall(r"^([^\s\"{}]{1,63})\s*(?://.*)?\n?\s*\{", text, re.M)))
        others = sorted(set(re.findall(r"[^\s\"]{1,63}", text)) - set(names))
        rng = random.Random(1)
        names += [n.swapcase() for n in names[::7]] + rng.sample(others, min(200, len(others)))
        files = sorted(n for n in contents if n.lower().endswith(".shader"))
        write(out / name, files, contents, names)
    return [name for name, _ in sets]


def generate(out: Path, dist: Path, seed: int, count: int) -> None:
    sets = generated(out, seed, count) + from_packs(out, dist)
    (out / "sets").write_text("".join(f"{name}\n" for name in sets))
