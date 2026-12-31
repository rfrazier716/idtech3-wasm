#!/usr/bin/env python3
"""Every contract capability method has a real caller.

The #127 rule: a method on a client or server capability trait in
`rust/contracts` must be reached by a legacy adapter (the QVM
adapters decoding traps onto the contexts) or by the native proof
game. A method nobody calls is surface with no evidence behind it:
remove it, or give it a caller. Tests do not count as callers.

  python3 tools/check-capability-callers.py            # this tree
  python3 tools/check-capability-callers.py --root DIR # another tree
  python3 tools/check-capability-callers.py --list     # method -> callers

Capability traits are the ones a context accessor lends (the
`fn NAME(&mut self) -> &mut dyn TRAIT` methods on the contexts), so a
new capability is picked up without editing this script. A call is
counted when, in a caller source with test modules cut, the method is
called on that trait's accessor (`.cvars().register(`, across
rustfmt line breaks), on a local named after the accessor
(`cvars.read(`), as `Trait::method(`, or, in the qagame adapter,
on its `scope` (the engine scope that implements every server
capability). The scan is lexical: a name match is evidence to look
at, not proof; a miss is a failure to fix.

Exit 0: every method has a caller. Exit 1: the uncalled methods are
listed with their trait and contract file. Seeded-fault tests:
tools/tests/test_capability_callers.py.
"""
import argparse
import re
import sys
from pathlib import Path

CONTRACTS = ("rust/contracts/src/client.rs", "rust/contracts/src/server.rs")

# Caller sources: (label, directory, side, scope-receiver allowed).
# A trait lent by a client context counts client callers, one lent by
# a server context server callers; a trait both lend (cvars, vfs,
# clock, log) counts either.
CALLERS = (
    ("adapter", "rust/runtime/src/client_game", "client", False),
    ("adapter", "rust/runtime/src/qagame", "server", True),
    ("proof", "rust/pushcube-client/src", "client", False),
    ("proof", "rust/pushcube-server/src", "server", False),
)
SIDES = {"rust/contracts/src/client.rs": "client",
         "rust/contracts/src/server.rs": "server"}

ACCESSOR = re.compile(
    r"pub fn (\w+)\(&mut self\)\s*->\s*&mut dyn (\w+)\s*\{")
TRAIT = re.compile(r"^pub trait (\w+)\s*\{", re.M)
METHOD = re.compile(r"\bfn (\w+)\s*[<(]")


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def trait_body(text, start):
    """Text of the brace block opening at or after `start`."""
    open_at = text.index("{", start)
    depth = 0
    for i in range(open_at, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return text[open_at + 1:i]
    raise ValueError("unbalanced trait block")


def capabilities(root):
    """-> {trait: (accessors, sides, [methods], contract file)}."""
    accessors, sides, traits = {}, {}, {}
    for rel in CONTRACTS:
        path = root / rel
        if not path.is_file():
            continue
        text = strip_comments(path.read_text())
        for name, trait in ACCESSOR.findall(text):
            accessors.setdefault(trait, set()).add(name)
            sides.setdefault(trait, set()).add(SIDES[rel])
        for m in TRAIT.finditer(text):
            body = trait_body(text, m.end() - 1)
            traits[m.group(1)] = (METHOD.findall(body), rel)
    return {t: (accessors[t], sides[t], *traits[t])
            for t in accessors if t in traits}


TEST_MOD = re.compile(
    r"#\[cfg\((?:test|all\(\s*test\b[^)]*\))\)\]"
    r"(?:\s*#\[[^\]]*\])*\s*mod \w+\s*\{")


def cut_tests(text):
    """Source without test modules (tests are not callers).

    Attributes may intervene between `#[cfg(test)]` and the `mod`
    (cgame.rs carries an `#[allow(...)]` there), and the cfg may
    be `all(test, ...)`.
    """
    out, i = [], 0
    for m in TEST_MOD.finditer(text):
        if m.start() < i:
            continue
        out.append(text[i:m.start()])
        body = trait_body(text, m.end() - 1)
        i = m.end() - 1 + len(body) + 2
    out.append(text[i:])
    return "".join(out)


def caller_sources(root):
    for label, rel, side, scope in CALLERS:
        base = root / rel
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*.rs")):
            text = cut_tests(strip_comments(path.read_text()))
            # Join rustfmt chains: `)\n    .method(` and a local
            # receiver broken the same way (`cvars\n    .read(` in
            # guestio.rs) both become one line.
            text = re.sub(r"([\w)])\s*\.\s*([A-Za-z_])",
                          r"\1.\2", text)
            yield label, path.relative_to(root), side, text, scope


def find_callers(root):
    caps = capabilities(root)
    sources = list(caller_sources(root))
    found = {}
    for trait, (accessors, sides, methods, contract) in caps.items():
        for method in methods:
            pats = [rf"\b{trait}::{method}\s*\("]
            for acc in accessors:
                pats.append(rf"\.{acc}\(\)\.{method}\s*\(")
                pats.append(rf"(?<![\w.]){acc}\.{method}\s*\(")
            any_pat = re.compile("|".join(pats))
            scope_pat = re.compile(rf"\bscope\.{method}\s*\(")
            hits = []
            for label, rel, side, text, scope in sources:
                if side not in sides:
                    continue
                if any_pat.search(text) or (scope and scope_pat.search(text)):
                    hits.append(f"{label}:{rel}")
            found[(trait, method)] = (contract, hits)
    return found


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", type=Path,
                    default=Path(__file__).resolve().parent.parent)
    ap.add_argument("--list", action="store_true",
                    help="print every method with its callers")
    args = ap.parse_args(argv)
    found = find_callers(args.root)
    if not found:
        print("capability-callers: no capability traits found under "
              f"{args.root}/rust/contracts (wrong --root?)")
        return 1
    missing = [(t, m, c) for (t, m), (c, hits) in sorted(found.items())
               if not hits]
    if args.list:
        for (t, m), (_, hits) in sorted(found.items()):
            print(f"{t}::{m}: {', '.join(hits) or 'NO CALLER'}")
    if missing:
        print(f"capability-callers: {len(missing)} capability method(s) "
              "with no adapter or proof caller:")
        for trait, method, contract in missing:
            print(f"  {trait}::{method} ({contract})")
        print("fix: decode a trap onto it in the adapter, call it from "
              "the proof game, or remove it from the contract (#127)")
        return 1
    print(f"capability-callers: {len(found)} methods over "
          f"{len({t for t, _ in found})} capability traits, all called")
    return 0


if __name__ == "__main__":
    sys.exit(main())
