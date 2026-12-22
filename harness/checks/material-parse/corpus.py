"""Definitions of materials: generated ones, and those of the build's packs."""
import random
import re
import zipfile
from pathlib import Path

# ignoreDstAlpha genNormalMaps parallaxMapping baseNormalX baseNormalY baseParallax
# baseSpecular baseGloss pbr sunShadows greyscale detailtextures, then: has a
# lightmap, map has light directions
STOCK = "1 0 0 1 1 0.05 0.04 0.3 0 1 0 1 "
SETTINGS = [
    STOCK + "1 0",
    STOCK + "0 0",
    "0 1 1 0.5 2 0.1 0.2 0.7 1 1 0 0 1 1",
    "0 1 0 1.5 1 0.2 0.5 0.1 0 0 0.3 1 0 1",
    "1 0 1 1 0.25 0.05 0.04 0.3 1 0 1.5 0 1 0",
    "0 0 0 1 1 0.05 0.04 0.3 0 1 -2 0 1 1",
]

NUMBERS = ["0", "1", "0.5", "-1", "2", ".25", "-.75", "10", "90", "255", "256", "0.1", "1e2", "1e-3"]
ODD_NUMBERS = ["x", "1x", "1.2.3", "-", "+", ".", "-.", "+.5", "5.", "1e", "1e+", "-0", "0x", "0x10", "-0x1.8p1", "0X.8",
               "0xfffffffffffffffff", "1e400", "-1e400", "1e-60", "inf", "-Infinity", "nan", "-nan", "16777217",
               "3.4028236e38", "0.1249999999", "8191", "1e10", "0.30000001192092896", "000012", "1,5", "(", ")"]
PICTURES = ["textures/base/wall.tga", "gfx/a.jpg", "models/m", "a", "n" * 70, '"two words"', "missing.tga", "caf\xe9"]
WAVES = ["sin", "square", "triangle", "sawtooth", "inversesawtooth", "noise"]
FACTORS = ["GL_ONE", "GL_ZERO", "GL_DST_COLOR", "GL_ONE_MINUS_DST_COLOR", "GL_SRC_COLOR", "GL_ONE_MINUS_SRC_COLOR",
           "GL_SRC_ALPHA", "GL_ONE_MINUS_SRC_ALPHA", "GL_DST_ALPHA", "GL_ONE_MINUS_DST_ALPHA", "GL_SRC_ALPHA_SATURATE"]
SURFACES = """water slime lava playerclip monsterclip nodrop nonsolid origin trans detail structural areaportal
    clusterportal donotenter fog sky lightfilter alphashadow hint slick noimpact nomarks ladder nodamage metalsteps
    flesh nosteps nodraw pointlight nolightmap nodlight dust""".split()

# One line each. N is a number, W a wave, P a picture, F a blend factor, S a
# surface property, V a vector, {a b} a choice.
GENERAL = """
qer_editorimage P
qerAnything N N
q3map_sun N N N N N N
q3map_sunExt N N N N N N N N
q3gl2_sun N N N N N N
q3gl2_sun N N N N N N N
q3gl2_sun N N N N N N N N
q3gl2_tonemap N N N N N
deformVertexes wave N W N N N N
deformVertexes normal N N
deformVertexes move N N N W N N N N
deformVertexes bulge N N N
deformVertexes {projectionShadow autoSprite autoSprite2 text text0 text3 text7 text8 textx unknown}
tessSize N
clampTime N
q3map_surfacelight N
q3mapAnything
surfaceparm S
surfaceparm {unknown solid}
nomipmaps
nopicmip
polygonOffset
entityMergable
fogparms V N
fogparms V N N N
portal
skyparms P N P
skyparms {- env/sky env/missing} N {- env/near nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn}
light N
cull {none twosided disable back backside backsided front}
sort {portal sky opaque decal seeThrough banner additive nearest underwater}
sort N
""".strip().splitlines()
STAGE = """
map P
map $whiteimage
map $lightmap
map $deluxemap
map {$unknown *white}
clampmap P
clampmap $lightmap
animMap N P P
animMap N P P P P P P P P P P
animMap N P P P P P
videoMap {a.roq b.roq missing.roq}
alphaFunc {GT0 LT128 GE128 unknown}
depthFunc {lequal equal unknown}
detail
blendfunc {add filter blend}
blendfunc F F
stage {diffuseMap normalMap bumpMap normalParallaxMap bumpParallaxMap specularMap unknown}
specularReflectance N
specularExponent N
gloss N
roughness N
parallaxDepth N
normalScale N
normalScale N N
normalScale N N N
specularScale N N
specularScale N N N
specularScale N N N N
rgbGen wave W N N N N
rgbGen const V
rgbGen {identity identityLighting entity oneMinusEntity vertex exactVertex vertexLit exactVertexLit}
rgbGen {lightingDiffuse oneMinusVertex unknown}
alphaGen wave W N N N N
alphaGen const N
alphaGen {identity entity oneMinusEntity vertex lightingSpecular oneMinusVertex unknown}
alphaGen portal N
tcGen {environment lightmap texture base unknown}
texgen {environment lightmap}
tcGen vector V V
tcMod turb N N N N
tcMod scale N N
tcMod scroll N N
tcMod stretch W N N N N
tcMod transform N N N N N N
tcMod rotate N
tcMod {entityTranslate unknown}
depthwrite
""".strip().splitlines()
STRAY = ["unknown", '""', "{", "}", '"}"', "{x", "}x", "1", "//", '"', "q3ma", "map", "cull", "\x7f", "\xff"]


def words(rng: random.Random, form: str, odd: float = 0.15) -> list[str]:
    """One way to fill in a form."""
    def number():
        return rng.choice(ODD_NUMBERS) if rng.random() < odd else rng.choice(NUMBERS)

    fill = {"N": number, "W": lambda: rng.choice(WAVES) if rng.random() > odd else "unknown",
            "P": lambda: rng.choice(PICTURES[:4] if rng.random() > odd else PICTURES),
            "F": lambda: rng.choice(FACTORS), "S": lambda: rng.choice(SURFACES),
            "V": lambda: f"( {number()} {number()} {number()} )"}
    out = []
    for part in re.findall(r"\{[^}]*\}|\S+", form):
        if part[0] == "{":
            out.append(rng.choice(part[1:-1].split()))
        else:
            out += fill[part]().split(" ") if part in fill and part != "P" else [fill[part]() if part in fill else part]
    return out


def line(rng: random.Random, form: str, mistakes: float) -> str:
    parts = words(rng, form)
    if rng.random() < 0.3:
        parts[0] = rng.choice([str.upper, str.lower, str.swapcase])(parts[0])
    if rng.random() < mistakes:
        what = rng.randrange(6)
        at = rng.randrange(len(parts))
        if what == 0:
            parts = parts[:at + 1]
        elif what == 1:
            parts.insert(at + 1, rng.choice(STRAY + ODD_NUMBERS))
        elif what == 2:
            parts[at] = rng.choice(STRAY + ODD_NUMBERS)
        elif what == 3 and '"' not in "".join(parts):
            parts[at:] = ['"' + " ".join(parts[at:]) + '"']
        elif what == 4:
            parts[at] += rng.choice(["\n", "\n\n", "\r\n", " // x\n", "\t/* y\n */", "\x01"])
        else:
            parts.append(rng.choice(["", "extra", "0", '""']))
    return " ".join(parts) + (" " if rng.random() < mistakes / 4 else "\n")


def definition(rng: random.Random, mistakes: float) -> str:
    out = rng.choice(["\n{\n", " {\n", "{", " { ", "\n\n{ // x\n"])
    lines = [line(rng, rng.choice(GENERAL), mistakes) for _ in range(rng.choice([0, 0, 1, 1, 2, 3, 6]))]
    for _ in range(rng.choice([0, 1, 1, 1, 2, 2, 3, 4, 8, 9])):
        stage = [line(rng, rng.choice(STAGE), mistakes) for _ in range(rng.choice([0, 1, 2, 3, 4, 6, 9]))]
        if rng.random() < 0.9:
            stage.insert(0, line(rng, rng.choice(STAGE[:3]), mistakes))
        lines.append("{\n" + "".join(stage) + "}\n")
    if rng.random() < 0.3:
        rng.shuffle(lines)
    out += "".join(lines) + "}\n"
    if rng.random() < mistakes:
        at = rng.randrange(len(out))
        out = out[:at] + rng.choice(STRAY + ["\n", " ", ""]) + out[at + rng.randrange(3):]
    return out + rng.choice(["", "next { map x }\n", "}", "\n{"])


def each_form(rng: random.Random) -> list[str]:
    """Every line whole, cut off behind each word, and with odd numbers; every
    choice; every pair of blend factors."""
    out = []
    for forms, frame in ((GENERAL, "{{\n{}\nsort 4\n{{\nmap a\n}}\n}}"), (STAGE, "{{\n{{\nmap a\n{}\nrgbGen entity\n}}\n}}"),
                         (STAGE, "{{\n{{\n{}\n}}\n{{\nmap b\nblendfunc add\n}}\n}}")):
        for form in forms:
            for choice in [c for group in re.findall(r"\{([^}]*)\}", form)[:1] for c in group.split()] or [None]:
                whole = words(rng, form if choice is None else re.sub(r"\{[^}]*\}", choice, form, count=1), odd=0)
                out += [frame.format(" ".join(whole[:n])) for n in range(1, len(whole) + 1)]
            for _ in range(8):
                out.append(frame.format(" ".join(words(rng, form, odd=0.7))))
    out += [f"{{\n{{\nmap a\n{blend}blendfunc {a} {b}\n}}\n{{\nmap b\nblendfunc {a} {b}\n{write}}}\n}}"
            for a in FACTORS for b in FACTORS for blend, write in (("blendfunc blend\n", ""), ("", "depthwrite\n"))]
    out += [f"{{\nsurfaceparm {name}\n{{\nmap a\n}}\n}}" for name in SURFACES]
    out += [f"{{\n{{\nmap a\nspecularExponent {n}\nrgbGen const ( {n} 0 1 )\nalphaGen const {n}\ntcMod rotate {n}\n}}\n"
            f"clampTime {n}\nsort {n}\n}}" for n in NUMBERS + ODD_NUMBERS]
    return out


# What the forms above do not reach, or rarely
SPECIAL = [
    "", "x", "{", "{ {", "{ }", "} {", '"" { map a }', "{foo\n{map\nmap a\n}bar\n}baz",
    # left over from the line before
    "{ { map a\nrgbGen wave square 1 2 3 4\nrgbGen identity\nrgbGen wave sin 9\n} }",
    "{ { map a\nalphaGen wave square 1 2 3 4\nalphaGen wave\n} }",
    "{ { map a\ntcGen vector ( 1 2 3 ) ( 4 5 6 )\ntcGen vector ( 7 8\n} }",
    "{ { map a\nblendfunc add\nblendfunc GL_ZERO\n} }",
    "{ fogparms ( 1 2 3 ) 4\nfogparms ( 5 6\nsurfaceparm fog }",
    # a line that is too short takes the next one with it
    "{ q3gl2_tonemap 1 2\nsort 9\n{ map a\n} }", "{ q3map_sun 1 2 3\nsort 9\n{ map a\n} }",
    "{ q3gl2_sun 1 2 3 4 5 6\nsort 9\n{ map a\n} }", '{ q3map_sun 1 1 1 1 1 "" sort 9\n{ map a\n} }',
    "{ q3gl2_tonemap 1 2 3 4 5",
    # pictures that replace others
    "{ { animMap 2 a b c\nmap d\n} }", "{ { map a\nanimMap 2\n} }", "{ { map a\nanimMap 2 b\nclampmap c\n} }",
    "{ { animMap 1 a b c d e\nanimMap 3 f g h i j\n} }", "{ { animMap 1 a b c missing d\nsort 1\n} }",
    "{ { videoMap a.roq\nmap b\n} }", "{ { map b\nvideoMap missing.roq\n} }", "{ { videoMap missing.roq\n} }",
    "{ { videoMap a.roq\nvideoMap missing.roq\n} }",
    "{ { stage normalParallaxMap\nanimMap 1 a b\nmap c\n} { map c\nstage normalMap\n} }",
    "{ { map a\n} nomipmaps { clampmap b\n} }", "{ nopicmip { map a\nclampmap b\n} }",
    # stages without pictures, and detail, as the first one
    "{ { blendfunc add\n} { map b\nblendfunc add\n} }", "{ { rgbGen entity\n} { map b\nblendfunc add\n} }",
    "{ { map a\ndetail\n} { map b\nblendfunc blend\n} { map c\nblendfunc add\n} }",
    "{ { detail\n} { map b\nblendfunc add\n} }", "{ { map a\ndetail\n} }",
    "{ " + "{ map a\ndetail\n} " * 8 + "}", "{ " + "{ map a\ndetail\n} { map $lightmap\nblendfunc filter\n} " * 4 + "}",
    "{ " + "{ map a\n} " * 8 + "}", "{ " + "{ map a\n} " * 9 + "}",
    # limits
    "{ " + "deformVertexes autosprite\n" * 4 + "{ map a\n} }", "{ " + "deformVertexes x\n" * 3 + "deformVertexes\n{ map a\n} }",
    "{ deformVertexes wave 0 sin 1 2 3 4\ndeformVertexes wave x\n{ map a\n} }",
    "{ { map a\n" + "tcMod rotate 1\n" * 4 + "} }", "{ q3map_sun 1 2 3 4 5 6\n{ map a\n" + "tcMod x\n" * 5 + "} }",
    "{ { map a\ntcMod rotate " + "1" * 1100 + "\n} }", "{ { map a\ntcMod " + "x " * 600 + "\n} }",
    "{ { map a\ntcMod scroll " + "0" * 1012 + " 37\n} }", "{ { map a\ntcMod scroll " + "0" * 1010 + " 37\n} }",
    "{ { map a\nalphaGen const " + "0" * 1022 + "15\n} }", "{ { map " + "m" * 1100 + "\n} }", "{ " + "u" * 1100 + " }",
    # quotes in tcMod are read twice
    '{ { map a\ntcMod "scroll 1 2"\ntcMod "scale" "3 4"\ntcMod rotate "5//6"\ntcMod "rotate\n7"\n} }',
    '{ { map a\ntcMod rotate "" 5\n} }', '{ { map a\ntcMod "/* scroll" 1 2\n} }', '{ { map a\ntcMod "/**/scroll" 1 2\n} }',
    # skies and fog
    "{ skyparms - 0 -\n}", "{ skyparms env/a 0\n}", "{ skyparms env/a 0\n{ map a\n} }", "{ skyparms\n{ map a\n} }",
    "{ nomipmaps skyparms env/a nan env/b\nskyparms - 7\n}", "{ skyparms env/missing 5 -\nsort 8\n}",
    "{ skyparms " + "s" * 56 + " 5 -\n}", "{ skyparms " + "s" * 57 + " 5 " + "t" * 200 + "\n}",
    "{ surfaceparm fog\nfogparms ( .5 .25 1 ) 300\n}", "{ surfaceparm fog\n}", "{ surfaceparm fog\nsort 3\npolygonOffset }",
    # order
    "{ polygonOffset\n{ map a\n} }", "{ polygonOffset\nsort 0\n{ map a\nblendfunc add\n} }", "{ portal\n{ map a\nblendfunc blend\n} }",
    "{ sort 3.5\n{ map a\nblendfunc add\n} }", "{ { map a\nblendfunc add\ndepthwrite\n} }", "{ { map a\n} { map b\nblendfunc add\n} }",
    "{ { map a\nblendfunc GL_ONE GL_ONE_MINUS_SRC_ALPHA\n} }", "{ { map a\nblendfunc GL_ZERO GL_ONE_MINUS_SRC_COLOR\n} }",
    "{ { map a\ndepthwrite\nblendfunc add\n} { map b\nblendfunc add\n} }",
    "{ { map $lightmap\nmap b\n} }", "{ { map $lightmap\ntcGen environment\n} }", "{ { map a\ntcGen lightmap\n} }",
    "{ { map a\nrgbGen vertex\nalphaGen identity\n} }", "{ { map a\nalphaGen entity\nrgbGen vertexLit\n} }",
    "{ { map a\nalphaGen portal\n} }", "{ { map a\nalphaGen portal 99\nalphaGen identity\n} }",
    "{ { map a\nrgbGen identity\nalphaGen identity\n} { map b\nrgbGen lightingDiffuse\n} }",
    '{ cull "none"\n"sort" "decal" { "map" "a b"\n} }', "{ cull none sort decal nopicmip { map a blendfunc add detail } }",
]

PIECE = re.compile(r"""[\x00-\x20\x80-\xff]+ | //[^\n]* | /\*(?:.*?\*/|.*) | "[^"]*(?:"|$) |
                       (?P<word>[^\x00-\x20\x80-\xff"][^\x00-\x20\x80-\xff]*)""", re.S | re.X)


def definitions_in(script: str) -> list[tuple[str, str]]:
    """Name and text of each definition. The text goes on a little behind it."""
    found, name, start, depth = [], None, 0, 0
    for piece in PIECE.finditer(script.partition("\0")[0]):
        word = piece["word"] or (piece[0].strip('"') if piece[0][0] == '"' else None)
        if word is None:
            continue
        if name is None:
            name, start = word, piece.end()
            continue
        depth += {"{": 1, "}": -1}.get(word, 0)
        if depth <= 0:
            found.append((name, script[start:piece.end() + 40]))
            name, depth = None, 0
    return found


def from_packs(dist: Path) -> dict[str, list[tuple[str, str]]]:
    packs = {}
    for pack in sorted((dist / "baseoa").glob("*.pk3")):
        with zipfile.ZipFile(pack) as archive:
            found = [d for n in sorted(archive.namelist()) if re.fullmatch(r"scripts/[^/]+\.(shader|mtr)", n, re.I)
                     for d in definitions_in(archive.read(n).decode("latin-1"))]
        if found:
            packs[pack.stem] = found
    return packs


def generate(out: Path, dist: Path, seed: int, count: int) -> dict[str, int]:
    """Writes the cases and says how many there are of each kind."""
    rng = random.Random(seed)
    cases = []

    def add(kind, name, text, settings):
        clean = re.sub(r"[^!-~]", "_", name)
        # A NUL would end the text in the middle; scripts are cut there before
        cases.append((f"{kind}/{clean}"[:63], text.replace("\0", ""), settings))

    for i, text in enumerate(SPECIAL + each_form(rng)):
        for k, settings in enumerate(SETTINGS):
            add("form", f"{i}.{k}", text, settings)
    for i in range(count):
        add("synth", str(i), definition(rng, rng.choice([0, 0.02, 0.1, 0.4])), rng.choice(SETTINGS))
    for pack, found in from_packs(dist).items():
        for name, text in found:
            for settings in SETTINGS[:3]:
                add("pack", f"{pack}/{name}", text, settings)
    with open(out, "wb") as f:
        for name, text, settings in cases:
            data = text.encode("latin-1")
            f.write(f"{name} {len(data)} {settings}\n".encode("latin-1") + data)
    kinds = [name.partition("/")[0] for name, _, _ in cases]
    return {kind: kinds.count(kind) for kind in ("form", "synth", "pack")}
