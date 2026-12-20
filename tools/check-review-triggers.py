#!/usr/bin/env python3
"""Review triggers for Rust slices (docs/fix-plan.md 3.5). Stdlib only.

  check-review-triggers.py                     all Rust code in rust/, binder/
  check-review-triggers.py --range main...HEAD what the range adds
  check-review-triggers.py --range main        same, up to the working tree
  check-review-triggers.py FILE...             these files

  --c-ref PATH   C file or directory the slice replaces; repeatable.
                 Default: all engine sources a Rust crate may replace.

A finding is a symptom of a 1:1 port. It starts a review and proves
nothing, and no finding is not a clean bill either. Exit status: 0 nothing
flagged, 1 flagged, 2 could not run. Tests: tools/tests/.

Triggers:
  names    over 10% of a crate's function names are C names. Case,
           underscores and the C module prefix (CM_, SV_, ...) are ignored.
           Counted per crate, so that other crates cannot dilute a port.
  file     a Rust file is named after a C file.
  status   a function returns a status as an integer.
  output   a parameter exists to return something.
  max      an array is sized by a MAX_* constant.
The last three do not apply to abi and binder. Test code is ignored.

The code is read as tokens, without types or macro expansion, so status and
output are heuristics; see the functions below.
"""
from __future__ import annotations

import argparse
import importlib.util
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import NamedTuple

spec = importlib.util.spec_from_file_location(
    "guardrails", Path(__file__).resolve().with_name("check-rust-guardrails.py"))
guardrails = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guardrails)
CheckError = guardrails.CheckError

THRESHOLD = 0.10
RUST_DIRS = ("rust", "binder")
MAY_LOOK_LIKE_C = ("rust/abi/", "binder/")
# Not references: guest modules stay QVM, third-party code is not ported.
C_ROOT = "engine/code"
NOT_REPLACED = ("cgame", "game", "q3_ui", "ui", "thirdparty", "tools")

# Names that Rust convention or a standard trait dictates. They say nothing
# about a port, so they count neither as matches nor towards the total.
CONVENTIONAL = {
    "new", "default", "from", "into", "tryfrom", "tryinto", "fromstr", "asref",
    "asmut", "deref", "derefmut", "borrow", "clone", "drop", "eq", "cmp",
    "partialcmp", "hash", "fmt", "index", "indexmut", "next", "iter", "itermut",
    "intoiter", "get", "getmut", "len", "isempty", "main",
}


class Function(NamedTuple):
    name: str
    first: int      # line of `fn`
    last: int       # last line of the signature
    params: list    # tokens of each parameter
    returns: list   # tokens of the return type; [] if there is none
    body: list
    end: int        # last line of the body


class Finding(NamedTuple):
    trigger: str
    where: str
    text: str


# ---------------------------------------------------------------- Rust

OPEN, CLOSE = {"(", "[", "{"}, {")", "]", "}"}


def closing(toks, i) -> int:
    """Index of the bracket that closes the one at i."""
    depth = 0
    for j in range(i, len(toks)):
        if toks[j][0] == "punct":
            depth += (toks[j][1] in OPEN) - (toks[j][1] in CLOSE)
            if depth == 0:
                return j
    raise CheckError(f"line {toks[i][2]}: unbalanced {toks[i][1]}")


def split_commas(toks):
    """Split at commas outside brackets, angle brackets included."""
    parts, depth, prev = [[]], 0, ""
    for tok in toks:
        text = tok[1] if tok[0] == "punct" else ""
        depth += (text in OPEN or text == "<") - (
            text in CLOSE or text == ">" and prev != "-")
        prev = text
        if text == "," and depth == 0:
            parts.append([])
        else:
            parts[-1].append(tok)
    return [p for p in parts if p]


def without_tests(toks):
    """Drop items marked #[test] or #[cfg(test)]."""
    out, i = [], 0
    while i < len(toks):
        if toks[i][1] == "#" and i + 1 < len(toks) and toks[i + 1][1] == "[":
            end = closing(toks, i + 1)
            words = [t[1] for t in toks[i + 2:end] if t[0] == "ident"]
            if words == ["test"] or words[:1] == ["cfg"] and "test" in words \
                    and "not" not in words:
                i = end + 1
                while i < len(toks) and toks[i][1] not in (";", "{"):
                    i = closing(toks, i) + 1 if toks[i][1] in OPEN else i + 1
                i = closing(toks, i) + 1 if i < len(toks) and toks[i][1] == "{" else i + 1
                continue
        out.append(toks[i])
        i += 1
    return out


def functions(toks) -> list[Function]:
    out = []
    for i, tok in enumerate(toks[:-1]):
        # `fn(` is a function pointer type.
        if not guardrails.is_word(tok, "fn") or toks[i + 1][0] != "ident":
            continue
        j, depth = i + 2, 0
        while toks[j][1] != "(" or depth:
            text = toks[j][1]
            depth += (text == "<") - (text == ">" and toks[j - 1][1] != "-")
            j += 1
        end = closing(toks, j)
        params, returns, body = split_commas(toks[j + 1:end]), [], []
        j = end + 1
        target = None
        while j < len(toks) and toks[j][1] not in ("{", ";"):
            stop = closing(toks, j) if toks[j][1] in OPEN else j
            if toks[j][1] == ">" and toks[j - 1][1] == "-" and target is None:
                target = returns
            elif guardrails.is_word(toks[j], "where"):
                target = []
            elif target is not None:
                target += toks[j:stop + 1]
            j = stop + 1
        last = toks[j - 1][2]
        if j < len(toks) and toks[j][1] == "{":
            close = closing(toks, j)
            body, j = toks[j:close + 1], close
        out.append(Function(toks[i + 1][1].removeprefix("r#"), tok[2], last,
                            params, returns, body, toks[min(j, len(toks) - 1)][2]))
    return out


INTEGER = re.compile(r"[iu](8|16|32|64|128|size)|c_u?(int|long|short|char)|qboolean")
CODE_NAME = re.compile(r"[A-Z][A-Z0-9_]+")


def returned_codes(body) -> set[str]:
    """Literals and constants in `return X` or as the value of a block."""
    codes = set()
    for i, (kind, text, _) in enumerate(body[:-1]):
        if kind != "num" and not (kind == "ident" and CODE_NAME.fullmatch(text)):
            continue
        before, sign = i - 1, ""
        if body[before][1] == "-":
            before, sign = before - 1, "-"
        if body[before][1] == "return" and body[i + 1][1] in (";", "}", ",") \
                or body[before][1] in ("{", ";", "}") and body[i + 1][1] == "}":
            codes.add(sign + text)
    return codes


def integer_status(fn: Function) -> str | None:
    """The error of a Result is an integer, or the result is an integer and
    the body returns a negative code or at least two different codes. One
    code next to computed values, as in `return 0`, is an ordinary number."""
    if not fn.returns:
        return None
    shown = "".join(t[1] for t in fn.returns)
    if any(t[1] == "Result" for t in fn.returns):
        start = next(i for i, t in enumerate(fn.returns) if t[1] == "<") \
            if any(t[1] == "<" for t in fn.returns) else len(fn.returns)
        args = split_commas(fn.returns[start + 1:-1])
        if len(args) > 1 and INTEGER.fullmatch(args[-1][-1][1]):
            return f"fails with an integer ({shown})"
        return None
    if not INTEGER.fullmatch(fn.returns[-1][1]):
        return None
    codes = returned_codes(fn.body)
    if len(codes) > 1 or any(c.startswith("-") for c in codes):
        return f"returns {shown} codes {', '.join(sorted(codes))}"
    return None


SCALAR = re.compile(r"[iuf](8|16|32|64|128|size)|bool|char|c_\w+|qboolean|Option")
OUTPUT_NAME = re.compile(r"(p_)?(out|output|result|results|ret|dest|dst)(_\w+)?|\w+_out")


def output_parameters(fn: Function):
    """`*mut`; `&mut` to a number, bool or Option; `&mut` named like an
    output; any `&mut` of a function that returns nothing, a bool or an
    integer, as in C. `self` is state, and `dyn` and `impl` are services."""
    if fn.name in ("fmt", "hash"):
        return
    c_shape = not fn.returns or len(fn.returns) == 1 and (
        fn.returns[0][1] == "bool" or INTEGER.fullmatch(fn.returns[0][1]))
    for param in fn.params:
        colon = next((i for i, t in enumerate(param) if t[1] == ":"), None)
        if colon is None:
            continue
        name = param[colon - 1][1]
        kind = [t[1] for t in param[colon + 1:] if t[0] != "life"]
        if kind[:2] == ["*", "mut"]:
            yield name, "raw pointer"
        elif name != "self" and kind[:2] == ["&", "mut"] and len(kind) > 2 \
                and kind[2] not in ("dyn", "impl"):
            if SCALAR.fullmatch(kind[2]) or OUTPUT_NAME.fullmatch(name) or c_shape:
                yield name, "".join(["&mut ", *kind[2:]])


def max_arrays(toks):
    """(line, constant) for [T; MAX_X], vec![v; MAX_X], Fixed<T, MAX_X>."""
    for i, (kind, text, line) in enumerate(toks):
        if kind != "ident" or not text.startswith("MAX_"):
            continue
        # Back to the start of the length, over a path, cast or arithmetic.
        j = i - 1
        while toks[j][0] in ("ident", "num") or toks[j][1] in "(:+-*/":
            j -= 1
        k = i + 1
        while k < len(toks) and (toks[k][0] in ("ident", "num")
                                 or toks[k][1] in "):+-*/"):
            k += 1
        ends = (toks[j][1], toks[k][1] if k < len(toks) else "")
        if ends in ((";", "]"), (",", ">")):
            yield line, text


# ---------------------------------------------------------------- C

def flat(name: str) -> str:
    return name.replace("_", "").lower()


C_NOISE = re.compile(r'/\*.*?\*/|//[^\n]*|"(?:[^"\\\n]|\\.)*"'
                     r"|__attribute__\s*\(\(.*?\)\)+", re.S)
C_FUNCTION = re.compile(r"^[A-Za-z_][\w \t*]*?[\s*](\w+)\s*\([^;{}]*\)\s*\{", re.M)


def c_names(files: list[Path]) -> dict[str, str]:
    """Normalized name, with and without module prefix -> C function."""
    names: dict[str, str] = {}
    for path in files:
        text = C_NOISE.sub(" ", path.read_text(errors="replace"))
        for name in C_FUNCTION.findall(text):
            names.setdefault(flat(name), name)
            prefix, _, rest = name.partition("_")
            if prefix and rest:
                names.setdefault(flat(rest), name)
    return names


def c_files(root: Path, refs: list[Path]) -> list[Path]:
    if not refs:
        base = root / C_ROOT
        refs = [d for d in sorted(base.glob("*")) if d.name not in NOT_REPLACED]
    out = []
    for ref in refs:
        if ref.is_dir():
            out += sorted(p for p in ref.rglob("*") if p.suffix in (".c", ".h"))
        elif ref.is_file():
            out.append(ref)
        else:
            raise CheckError(f"no such C reference: {ref}")
    return out


# ---------------------------------------------------------------- selection

class Source(NamedTuple):
    path: str               # relative to the root
    text: str
    lines: set | None       # lines the slice adds; None means all

    def has(self, first: int, last: int) -> bool:
        return self.lines is None or any(n in self.lines for n in range(first, last + 1))


def is_product(path: str) -> bool:
    return path.endswith(".rs") and not guardrails.TEST_DIRS & set(path.split("/")[:-1])


def git(root: Path, *args: str) -> str:
    r = subprocess.run(["git", *args], cwd=root, capture_output=True, text=True)
    if r.returncode:
        raise CheckError(f"git {args[0]}: {r.stderr.strip()}")
    return r.stdout


def range_sources(root: Path, revs: str) -> list[Source]:
    if revs.startswith("-"):
        raise CheckError(f"not a revision: {revs}")
    m = re.fullmatch(r"(.*?)\.\.\.?(.*)", revs)
    end = (m[2] or "HEAD") if m else None   # None: the working tree
    diff = ("diff", "--no-ext-diff", "--no-renames", "--diff-filter=d")
    out = []
    names = git(root, *diff, "--name-only", "-z", revs, "--", *RUST_DIRS)
    for path in filter(is_product, names.split("\0")):
        hunks = re.findall(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@",
                           git(root, *diff, "-U0", revs, "--", path), re.M)
        lines = {int(start) + i for start, n in hunks for i in range(int(n or 1))}
        text = git(root, "show", f"{end}:{path}") if end else (root / path).read_text()
        out.append(Source(path, text, lines))
    if end is None:
        new = git(root, "ls-files", "-z", "-o", "--exclude-standard", "--", *RUST_DIRS)
        out += [Source(p, (root / p).read_text(), None)
                for p in filter(is_product, new.split("\0"))]
    return out


def file_sources(root: Path, files: list[str]) -> list[Source]:
    out = []
    for file in files:
        path = os.path.relpath(os.path.realpath(file), root)
        if not path.endswith(".rs"):
            raise CheckError(f"not a Rust file: {file}")
        if is_product(path):
            out.append(Source(path, (root / path).read_text(), None))
        else:
            print(f"skipped, test code: {path}")
    return out


# ---------------------------------------------------------------- triggers

def crate_of(path: str) -> str:
    head, src, _ = path.partition("/src/")
    return head if src else os.path.dirname(path) or "."


def stem(path: str) -> str:
    """The module a file defines; "" for lib.rs and main.rs."""
    p = Path(path)
    name = p.parent.name if p.stem == "mod" else p.stem
    return "" if name in ("lib", "main", "build", "src") else flat(name)


def review(root: Path, sources: list[Source], refs: list[Path]):
    """(findings, notes)"""
    reference = c_files(root, refs)
    names = c_names(reference)
    if not names:
        raise CheckError("the C reference has no functions, so no name can match")
    # A file name is compared with every engine file, whatever the reference.
    stems: dict[str, str] = {}
    for p in [*reference, *c_files(root, [])]:
        if p.suffix == ".c":
            stems.setdefault(flat(p.stem), p.name)

    findings, counted, matched = [], {}, {}
    for source in sources:
        path = source.path
        try:
            toks = without_tests(guardrails.lex(source.text))
            fns = functions(toks)
        except (CheckError, IndexError) as e:
            raise CheckError(f"{path}: cannot read ({e})") from None
        if stem(path) in stems:
            findings.append(Finding("file", path, f"named after {stems[stem(path)]}"))
        for fn in fns:
            name = flat(fn.name)
            if not source.has(fn.first, fn.last) or name in CONVENTIONAL:
                continue
            crate = crate_of(path)
            counted[crate] = counted.get(crate, 0) + 1
            if name in names:
                matched.setdefault(crate, []).append(
                    f"{fn.name} = {names[name]} ({path}:{fn.first})")
        if path.startswith(MAY_LOOK_LIKE_C):
            continue
        for fn in fns:
            where = f"{path}:{fn.first}"
            status = integer_status(fn)
            if status and source.has(fn.first, fn.end):
                findings.append(Finding("status", where, f"{fn.name} {status}"))
            if source.has(fn.first, fn.last):
                findings += [Finding("output", where, f"{fn.name}: {param}: {kind}")
                             for param, kind in output_parameters(fn)]
        findings += [Finding("max", f"{path}:{line}", f"array sized by {constant}")
                     for line, constant in max_arrays(toks) if source.has(line, line)]

    notes = [f"C reference: {len(reference)} files"]
    for crate, total in sorted(counted.items()):
        hits = matched.get(crate, [])
        share = f"{len(hits)} of {total} function names match C ({len(hits) / total:.0%})"
        notes.append(f"{crate}: {share}" + "".join(f"\n    {h}" for h in hits))
        if len(hits) > THRESHOLD * total:
            findings.append(Finding("names", crate, share))
    return findings, notes


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="*", metavar="FILE")
    ap.add_argument("--range", metavar="REVS", help="A..B, A...B, or A for the "
                    "working tree, untracked files included")
    ap.add_argument("--c-ref", action="append", type=Path, default=[], metavar="PATH")
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    args = ap.parse_args(argv)
    if args.files and args.range:
        ap.error("give files or --range, not both")
    root = args.root.resolve()
    try:
        if args.range:
            sources = range_sources(root, args.range)
        elif args.files:
            sources = file_sources(root, args.files)
        else:
            sources = file_sources(root, [
                str(root / f) for d in RUST_DIRS
                for f in guardrails.git_files(root, f"{d}/*.rs") if is_product(f)])
        if not sources:
            print("check-review-triggers: no Rust product code selected, nothing checked")
            return 0
        findings, notes = review(root, sources, args.c_ref)
    except (CheckError, OSError, UnicodeDecodeError, subprocess.CalledProcessError) as e:
        print(f"check-review-triggers: cannot run: {e}", file=sys.stderr)
        return 2
    print(f"{len(sources)} Rust files")
    print("\n".join(notes))
    for f in findings:
        print(f"REVIEW {f.trigger:6} {f.where}: {f.text}")
    print("check-review-triggers: " + (
        f"{len(findings)} findings. They call for a review; they prove nothing."
        if findings else "nothing flagged"))
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
