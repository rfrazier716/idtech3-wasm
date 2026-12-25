#!/usr/bin/env python3
"""Regenerate rewrite-share instrumentation (issue #5).

Reads the c-to-rust seams from binder/seams.toml, rewrites the seam table
in binder/src/stats.rs, rewrites the C name table in
engine/code/qcommon/rewrite_stats.h, and inserts a one-line stats guard
at the top of every binder extern "C" function that lacks one.
Idempotent: run it after adding a seam, then commit the result.

  python3 tools/gen-rewrite-stats.py           # regenerate in place
  python3 tools/gen-rewrite-stats.py --check   # fail if stale, write nothing

--check is what tools/sanity.py runs, so a seam added without
regenerating fails sanity (and the gate's admission check) instead of
silently going uncounted. --root judges another tree (the gate runs the
trusted copy of this script against the candidate).

The guard counts every crossing exactly and times 1 in 16 calls per seam
(sampled in binder/src/stats.rs). The stats export itself is excluded: it
is the reader, not a measured crossing.

A seam may carry `feature = "cbot"` in seams.toml: it exists only in
builds with that binder feature on (profiling-only cbot, IDT3_CBOT=1;
the PC parser flip, feature "rust-pc", IDT3_RUST_PC=1). Its stats
constant is cfg-gated in Rust and its name is #ifdef-gated in the C
table (macro IDT3_<FEATURE>), so a build without the feature carries
neither the seam nor its name, and REWRITE_SEAM_COUNT shrinks to the
seams that build actually links. Feature seams must stay last in
seams.toml, grouped by feature, or the indices of always-present
seams would shift between builds; this script refuses otherwise.
A feature seam's index is the always-present count plus the sizes of
the feature groups before it that are on in that build, so every
feature combination numbers its seams densely from zero.
"""
import argparse
import pathlib
import re
import sys

EXCLUDE = {"idt3_rs_rewrite_stats_json"}
FIX = "python3 tools/gen-rewrite-stats.py"


def seams(root):
    """[(symbol, feature-or-None)] for the c-to-rust seams, in file order."""
    toml = (root / "binder/seams.toml").read_text()
    triples = re.findall(
        r'symbol = "([^"]+)"\nkind = "[^"]+"\n'
        r'(?:feature = "([^"]+)"\n)?direction = "([^"]+)"', toml)
    entries = [(s, f or None) for s, f, d in triples
               if d == "c-to-rust" and s not in EXCLUDE]
    seen_features = []
    for symbol, feature in entries:
        if feature is None:
            if seen_features:
                sys.exit(f"{symbol}: always-present seam after a feature "
                         "seam; feature seams must stay last in "
                         "binder/seams.toml so stats indices do not "
                         "shift between builds")
        elif feature in seen_features[:-1]:
            sys.exit(f"{symbol}: feature {feature!r} seams are not "
                     "grouped; feature groups must stay contiguous in "
                     "binder/seams.toml so stats indices do not shift "
                     "between builds")
        elif not seen_features or seen_features[-1] != feature:
            seen_features.append(feature)
    return entries


def feature_groups(entries):
    """[(feature, [symbols])] in file order; always-present excluded."""
    groups = []
    for symbol, feature in entries:
        if feature is None:
            continue
        if groups and groups[-1][0] == feature:
            groups[-1][1].append(symbol)
        else:
            groups.append((feature, [symbol]))
    return groups


def feature_macro(feature):
    return "IDT3_" + feature.upper().replace("-", "_")


def const_name(symbol):
    return symbol.upper()


def const_line(indent, name, expr):
    """One generated const, wrapped the way rustfmt wraps it."""
    line = f"{indent}pub(crate) const {name}: usize = {expr};"
    if len(line) <= 100:
        return [line]
    return [f"{indent}pub(crate) const {name}: usize =",
            f"{indent}    {expr};"]


def table_text(entries, text):
    """stats.rs with the generated seam table replaced, or None if the
    markers are not found exactly once."""
    always = sum(1 for _, f in entries if not f)
    groups = feature_groups(entries)
    lines = ["pub(crate) mod seam {"]
    offset = 0
    for name, feature in entries:
        if feature is None:
            lines += const_line("    ", const_name(name), str(offset))
            offset += 1
            continue
        lines.append(f'    #[cfg(feature = "{feature}")]')
        prior = []
        for group_feature, symbols in groups:
            if group_feature == feature:
                within = symbols.index(name)
                break
            prior.append(f'if cfg!(feature = "{group_feature}") '
                         f"{{ {len(symbols)} }} else {{ 0 }}")
        expr = " + ".join([str(always)] + prior + [str(within)])
        lines += const_line("    ", const_name(name), expr)
    lines.append("}")
    lines.append("")
    if groups:
        terms = [str(always)] + [
            f'if cfg!(feature = "{f}") {{ {len(symbols)} }} else {{ 0 }}'
            for f, symbols in groups]
        line = "pub(crate) const SEAM_COUNT: usize = " + " + ".join(terms) + ";"
        if len(line) <= 100:
            lines.append(line)
        else:
            lines.append(f"pub(crate) const SEAM_COUNT: usize = {terms[0]}")
            lines += [f"    + {term}" for term in terms[1:-1]]
            lines.append(f"    + {terms[-1]};")
    else:
        lines.append(f"pub(crate) const SEAM_COUNT: usize = {always};")
    table = "\n".join(lines)
    new, n = re.subn(
        r"// BEGIN GENERATED SEAM TABLE.*?// END GENERATED SEAM TABLE",
        "// BEGIN GENERATED SEAM TABLE (tools/gen-rewrite-stats.py)\n"
        + table
        + "\n// END GENERATED SEAM TABLE",
        text,
        flags=re.S,
    )
    return new if n == 1 else None


def header_text(entries):
    always = [name for name, f in entries if not f]
    groups = feature_groups(entries)
    lines = [
        "/* Generated by tools/gen-rewrite-stats.py from binder/seams.toml.",
        " * Rewrite-share counters (issue #5); see binder/src/stats.rs. */",
        "#ifndef REWRITE_STATS_H",
        "#define REWRITE_STATS_H",
        "",
    ]
    if groups:
        names = ", ".join(f for f, _ in groups)
        lines += [
            f"/* Feature seams ({names}) exist only in their feature",
            " * builds; other builds carry neither them nor their names. */",
        ]
        for feature, symbols in groups:
            macro = feature_macro(feature)
            lines += [
                f"#ifdef {macro}",
                f"#define {macro}_SEAMS {len(symbols)}",
                "#else",
                f"#define {macro}_SEAMS 0",
                "#endif",
            ]
        terms = " + ".join([str(len(always))] +
                            [f"{feature_macro(f)}_SEAMS"
                             for f, _ in groups])
        lines.append(f"#define REWRITE_SEAM_COUNT ({terms})")
    else:
        lines.append(f"#define REWRITE_SEAM_COUNT {len(always)}")
    lines += [
        "",
        "static const char *const rewrite_seam_names[REWRITE_SEAM_COUNT] = {",
    ]
    lines += [f'\t"{name}",' for name in always]
    for feature, symbols in groups:
        lines.append(f"#ifdef {feature_macro(feature)}")
        lines += [f'\t"{name}",' for name in symbols]
        lines.append("#endif")
    lines += ["};", "", "#endif", ""]
    return "\n".join(lines)


def guarded_text(path_name, text, names, seen):
    """Binder source with a guard inserted into every seam function
    that lacks one. Returns (new_text, [inserted "file:symbol", ...]).
    Exits on a binder function seams.toml does not declare."""
    known = set(names)
    out = []
    pos = 0
    changed = []
    for m in re.finditer(r'extern "C" fn (idt3_rs_\w+)', text):
        name = m.group(1)
        if name not in known:
            sys.exit(f"{path_name}: {name} not in seams.toml c-to-rust list")
        seen.add(name)
        brace = text.index("{", m.end())
        # The opening brace of the body is the first '{' that ends a
        # line after the signature; signatures contain no braces.
        guard = f"\n    let _rewrite_guard = crate::stats::guard(crate::stats::seam::{const_name(name)});"
        if guard.strip() in text[brace:brace + 200]:
            continue
        out.append(text[pos:brace + 1])
        out.append(guard)
        pos = brace + 1
        changed.append(f"{path_name}:{name}")
    out.append(text[pos:])
    return "".join(out), changed


def plan(root):
    """-> (names, [(path, current_text, expected_text)], inserted).
    Pure: reads the tree, writes nothing."""
    entries = seams(root)
    names = [name for name, _ in entries]
    files = []
    stats = root / "binder/src/stats.rs"
    current = stats.read_text()
    expected = table_text(entries, current)
    if expected is None:
        sys.exit("stats.rs: generated-table markers not found exactly once")
    files.append((stats, current, expected))
    header = root / "engine/code/qcommon/rewrite_stats.h"
    current = header.read_text() if header.is_file() else ""
    files.append((header, current, header_text(entries)))
    seen = set()
    inserted = []
    for path in sorted((root / "binder/src").glob("*.rs")):
        if path.name == "stats.rs":
            continue
        current = path.read_text()
        expected, changed = guarded_text(path.name, current, names, seen)
        inserted += changed
        files.append((path, current, expected))
    missing = set(names) - seen
    if missing:
        sys.exit(f"seams with no binder function: {sorted(missing)}")
    return names, files, inserted


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--check", action="store_true",
                    help="fail if the generated table, header, or guards "
                         "are stale relative to binder/seams.toml; "
                         "write nothing")
    ap.add_argument("--root", type=pathlib.Path,
                    default=pathlib.Path(__file__).resolve().parent.parent,
                    help="tree to judge (default: this script's repo)")
    a = ap.parse_args(argv)
    root = a.root.resolve()
    names, files, inserted = plan(root)
    stale = [(p, cur, exp) for p, cur, exp in files if cur != exp]
    if a.check:
        if not stale:
            print(f"rewrite stats current: {len(names)} seams, "
                  "table, header, and guards match binder/seams.toml")
            return 0
        for path, _cur, _exp in stale:
            print(f"stale: {path.relative_to(root)}")
        for c in inserted:
            print(f"missing guard: {c}")
        print(f"rewrite-share instrumentation is stale relative to "
              f"binder/seams.toml ({len(names)} c-to-rust seams); "
              f"fix: {FIX}, then commit the result")
        return 1
    for path, _cur, expected in stale:
        path.write_text(expected)
    print(f"{len(names)} seams; guards inserted: {len(inserted)}")
    for c in inserted:
        print(" ", c)
    return 0


if __name__ == "__main__":
    sys.exit(main())
