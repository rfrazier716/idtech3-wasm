#!/usr/bin/env python3
"""Guardrails for the Rust engine. Stdlib only.

  check-rust-guardrails.py source            needs cargo, no engine build
  check-rust-guardrails.py product           needs tools/build.sh output;
                                             judges dist/host_web.wasm
                                             imports, cbot absence, size,
                                             and retired C absence in
                                             build/host_web.map
  check-rust-guardrails.py harness           needs tools/build-harness.sh
                                             output and emsdk; judges the
                                             harness/reference default
                                             (rust-pc + rust-botlib on,
                                             cbot off)
  check-rust-guardrails.py harness --feature cbot
                                             the harness build also had
                                             that binder feature on
                                             (IDT3_CBOT=1 profiling build)
  check-rust-guardrails.py harness --without-feature rust-pc
                                             escape-hatch harness build
                                             (IDT3_RUST_PC=0, likewise
                                             rust-botlib); feature seams
                                             not in the judged set must be
                                             absent from the library and
                                             unlinked in the harness build
  check-rust-guardrails.py harness --write-imports
                                             accept the current harness
                                             host imports
  check-rust-guardrails.py needs-reference   exit 0 if `harness` needs
                                             tools/build-reference-map.sh

Policy: rust/guardrails.toml, rust/DEPENDENCIES.md, rust/wasm-imports.txt,
rust/host-imports-target.txt, binder/seams.toml, binder/retired.toml.
Exit 1 if any check fails.
Tests, one seeded violation or more per rule: tools/tests/.

The source checks read tokens, not text, so comments and strings do not
count. They do not expand macros. `include!` and `#[path]` are rejected
in product code because they would hide files from these checks. Whether
a check's seeded fault is a good one is for review; the guardrail only
proves a fault-injection run exists.
"""
from __future__ import annotations

import argparse
import fnmatch
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from datetime import date
from pathlib import Path

WASM_TARGET = "wasm32-unknown-unknown"
# Binder features tools/build-harness.sh enables in the
# harness/reference default (M5 flip, 2026-12-25): Rust PC parser
# and Rust botlib, C kept behind IDT3_RUST_PC=0 /
# IDT3_RUST_BOTLIB=0 escape hatches. `harness` judges this
# configuration unless --feature / --without-feature say
# otherwise, so the default harness build must link these seams
# and must not link cbot's. The shipped raw product has no binder
# features; `product` judges its imports and cbot absence.
PRODUCT_FEATURES = ("rust-pc", "rust-botlib")
TEST_DIRS = {"tests", "benches", "examples"}
TEST_KINDS = {"test", "bench", "example"}


class CheckError(Exception):
    """A check could not run. Counts as a failure."""


# ---------------------------------------------------------------- Rust lexer

TOKEN = re.compile(r"""
    (?P<space>\s+ | //[^\n]*)
  | (?P<comment>/\*)
  | (?P<raw>(?:br|cr|r)(?P<hash>\#*)")
  | (?P<str>[bc]?"(?:[^"\\]|\\.)*")
  | (?P<char>b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])')
  | (?P<life>'\w+)
  | (?P<ident>(?:r\#)?[^\W\d]\w*)
  | (?P<num>\d\w*)
  | (?P<punct>.)
""", re.X | re.S)


def lex(text: str) -> list[tuple[str, str, int]]:
    """(kind, text, line) for every token; whitespace and comments dropped."""
    out, pos = [], 0
    while pos < len(text):
        m = TOKEN.match(text, pos)
        kind, end = m.lastgroup, m.end()
        if m["raw"]:
            close = text.find('"' + m["hash"], end)
            if close < 0:
                raise CheckError("unterminated raw string")
            kind, end = "str", close + 1 + len(m["hash"])
        elif kind == "comment":
            depth = 1
            while depth:
                n = re.compile(r"/\*|\*/").search(text, end)
                if not n:
                    raise CheckError("unterminated comment")
                depth += 1 if n[0] == "/*" else -1
                end = n.end()
        if kind not in ("space", "comment"):
            out.append((kind, text[pos:end], text.count("\n", 0, pos) + 1))
        pos = end
    return out


def is_word(tok, word: str) -> bool:
    return tok[0] == "ident" and tok[1] == word


def crate_attributes(toks) -> list[list[str]]:
    """The inner attributes (#![...]) at the top of a file."""
    attrs, i = [], 0
    while [t[1] for t in toks[i:i + 3]] == ["#", "!", "["]:
        depth, j = 1, i + 3
        while j < len(toks) and depth:
            depth += {"[": 1, "]": -1}.get(toks[j][1], 0)
            j += 1
        attrs.append([t[1] for t in toks[i + 3:j - 1]])
        i = j
    return attrs


# ---------------------------------------------------------------- repository

def git_files(root: Path, *patterns: str) -> list[str]:
    """Tracked files plus untracked ones that are not ignored."""
    out = subprocess.run(
        ["git", "ls-files", "-z", "-co", "--exclude-standard", "--", *patterns],
        cwd=root, check=True, capture_output=True, text=True).stdout
    return sorted(f for f in set(out.split("\0")) if f and (root / f).is_file())


def cargo(args: list[str], cwd: Path) -> subprocess.CompletedProcess:
    """Run cargo in `cwd`, where rustup finds the pinned toolchain."""
    exe = shutil.which("cargo") or str(Path.home() / ".cargo/bin/cargo")
    env = dict(os.environ)
    env["PATH"] = f"{Path(exe).parent}{os.pathsep}{env.get('PATH', '')}"
    return subprocess.run([exe, *args], cwd=cwd, env=env,
                          capture_output=True, text=True)


class Repo:
    def __init__(self, root: Path):
        self.root = root.resolve()
        with open(self.root / "rust/guardrails.toml", "rb") as f:
            self.policy = tomllib.load(f)
        self.crates = self.policy["crate"]
        self.by_path = {c["path"]: name for name, c in self.crates.items()}
        self._packages = None
        self._tokens = {}

    def rel(self, path) -> str:
        return os.path.relpath(os.path.realpath(path), self.root)

    def packages(self) -> dict[str, dict]:
        """Every local Cargo package by directory, whatever workspace it is in."""
        if self._packages is None:
            found, seen = {}, set()
            for manifest in git_files(self.root, "Cargo.toml", "*/Cargo.toml"):
                if manifest in seen:
                    continue
                r = cargo(["metadata", "--format-version", "1", "--locked"],
                          (self.root / manifest).parent)
                if r.returncode:
                    raise CheckError(f"cargo metadata for {manifest}: {r.stderr.strip()}")
                meta = json.loads(r.stdout)
                seen |= {manifest, self.rel(Path(meta["workspace_root"]) / "Cargo.toml")}
                for pkg in meta["packages"]:
                    if pkg["source"] is None:
                        path = self.rel(pkg["manifest_path"])
                        seen.add(path)
                        found[os.path.dirname(path)] = pkg
            if not found:
                raise CheckError("no Rust packages found")
            self._packages = found
        return self._packages

    def flag(self, crate_dir: str, name: str) -> bool:
        """A policy flag; false for a crate the policy does not list."""
        return bool(self.crates.get(self.by_path.get(crate_dir), {}).get(name))

    def rust_files(self, product_only=False) -> list[str]:
        files = git_files(self.root, "*.rs")
        if product_only:
            files = [f for f in files if not self.is_test_file(f)]
        return files

    def is_test_file(self, file: str) -> bool:
        """In tests/, benches/ or examples/ directly below a crate."""
        for crate_dir in self.packages():
            if file.startswith(crate_dir + "/"):
                return file[len(crate_dir) + 1:].split("/")[0] in TEST_DIRS
        return False

    def tokens(self, file: str):
        if file not in self._tokens:
            try:
                self._tokens[file] = lex((self.root / file).read_text())
            except CheckError as e:
                raise CheckError(f"{file}: {e}") from None
        return self._tokens[file]

    def roots(self, pkg):
        """Root source files of a package's non-test targets."""
        return [self.rel(t["src_path"]) for t in pkg["targets"]
                if not TEST_KINDS & set(t["kind"])]

    def toml_list(self, file: str, key: str) -> list[dict]:
        path = self.root / file
        if not path.exists():
            raise CheckError(f"{file} is missing")
        with open(path, "rb") as f:
            data = tomllib.load(f)
        if set(data) - {key}:
            raise CheckError(f"{file}: unknown keys {sorted(set(data) - {key})}")
        return data.get(key, [])


# ------------------------------------------------------------- source checks
# Each returns (errors, note).

def check_policy_paths(repo: Repo):
    """Every policy crate entry names a directory that exists.

    A stale entry pre-authorizes dependencies for a crate that is
    not there, so it fails loudly instead of passing vacuously.
    Dependency names must likewise resolve to listed crates.
    """
    errors = []
    for name, crate in sorted(repo.crates.items()):
        if not (repo.root / crate["path"]).is_dir():
            errors.append(f"crate.{name}: policy path {crate['path']} "
                          "does not exist; remove the entry or land "
                          "the crate")
        for dep in crate.get("deps", []):
            if dep not in repo.crates:
                errors.append(f"crate.{name}: dependency {dep} is not "
                              "a listed crate")
    return errors, f"{len(repo.crates)} policy crates"


def check_dependency_direction(repo: Repo):
    errors, edges = [], 0
    for crate_dir, pkg in repo.packages().items():
        name = repo.by_path.get(crate_dir)
        if name is None:
            errors.append(f"{crate_dir}: crate is not listed in rust/guardrails.toml")
            continue
        for dep in pkg["dependencies"]:
            if dep["source"] is not None:
                continue  # third-party: check_dependencies_approved
            edges += 1
            target = repo.rel(dep["path"])
            if repo.by_path.get(target) not in repo.crates[name]["deps"]:
                kind = f" ({dep['kind']} dependency)" if dep["kind"] else ""
                errors.append(f"{name} -> {repo.by_path.get(target, target)} "
                              f"is not an allowed edge{kind}")
    return errors, f"{len(repo.packages())} crates, {edges} edges"


SDK_MODULES = {"game", "cgame", "ui", "shared"}


def _tier_edge_error(name, crate, dep_name, dep):
    """Why one allowed-dependency edge breaks the SDK tiers, or None.

    The deps list in guardrails.toml is the allowlist; this is the
    shape every entry in it must have, so a future crate cannot be
    wired across the boundary by adding one line to the policy.
    """
    tier, dep_tier = crate.get("tier"), dep.get("tier")
    module, dep_module = crate.get("module"), dep.get("module")
    if tier == 0:
        if dep_tier != 0:
            return f"Tier 0 contract crate depends on Tier {dep_tier} {dep_name}"
        if dep_module:
            return (f"Tier 0 crate {name} depends on module API "
                    f"{dep_name}; no Tier 0 crate names a module API, "
                    "or the APIs could reach each other through it")
    elif tier == 1:
        if dep_tier == 0:
            if dep_module and dep_module != module:
                return (f"Tier 1 {module} crate depends on the {dep_module} "
                        f"API {dep_name}; game, cgame, and UI cannot name "
                        "each other")
            if module == "shared" and dep_module:
                return (f"Tier 1 shared crate depends on module API "
                        f"{dep_name}; shared code sees sdk-types and math only")
        elif dep_tier == 1:
            if dep_module != "shared" or module == "shared":
                return (f"Tier 1 {module} crate depends on Tier 1 "
                        f"{dep_module} crate {dep_name}; only shared crates "
                        "may be named across module slots")
        else:
            return (f"Tier 1 {module} crate depends on Tier {dep_tier} "
                    f"{dep_name}; game crates cannot name engine crates")
    elif tier == 2:
        if dep_tier not in (0, 2):
            return (f"Tier 2 engine crate depends on Tier {dep_tier} "
                    f"{dep_name}; the engine never depends on a game or "
                    "an app")
    elif tier == 3:
        if dep_tier == 3:
            return f"Tier 3 app crate depends on Tier 3 {dep_name}"
    return None


def check_sdk_tiers(repo: Repo):
    """The four-tier single-binary SDK dependency DAG.

    Every policy crate carries a tier. Tier 0 and non-legacy
    Tier 1 crates take no std or unsafe exemption: that is what
    makes no_std, forbid(unsafe_code), and zero globals hold for
    SDK game code by construction rather than by review. Legacy
    QVM guest crates are the named exception, only under guest/,
    and they retire with the transpiler.
    """
    errors = []
    for name, crate in sorted(repo.crates.items()):
        tier = crate.get("tier")
        if tier not in (0, 1, 2, 3):
            errors.append(f"crate.{name}: tier must be 0, 1, 2, or 3, "
                          f"got {tier!r}")
            continue
        module = crate.get("module")
        if tier in (0, 1) and module is not None and module not in SDK_MODULES:
            errors.append(f"crate.{name}: module {module!r} is not one of "
                          f"{sorted(SDK_MODULES)}")
        if tier == 1 and module is None:
            errors.append(f"crate.{name}: Tier 1 crate needs a module "
                          "(game, cgame, ui, or shared)")
        if tier in (2, 3) and module is not None:
            errors.append(f"crate.{name}: Tier {tier} crate takes no "
                          "module slot")
        legacy = bool(crate.get("legacy_guest"))
        if legacy and (tier != 1 or not (
                crate["path"].startswith("guest/")
                or crate["path"] == "harness/checks/qvm-traps/generated")):
            errors.append(f"crate.{name}: legacy_guest is only for Tier 1 "
                          "crates under guest/ (plus the generated QVM "
                          "guest bindings)")
        if tier in (0, 1) and not legacy:
            for flag in ("std", "unsafe"):
                if crate.get(flag):
                    errors.append(
                        f"crate.{name}: Tier {tier} SDK crate may not take "
                        f"the {flag} exemption; only legacy QVM guests do")
        for dep_name in crate.get("deps", []):
            dep = repo.crates.get(dep_name)
            if dep is None or dep.get("tier") not in (0, 1, 2, 3):
                continue  # policy paths check names the missing crate
            problem = _tier_edge_error(name, crate, dep_name, dep)
            if problem:
                errors.append(f"{name} -> {dep_name}: {problem}")
    counts = {tier: sum(1 for c in repo.crates.values()
                         if c.get("tier") == tier)
              for tier in (0, 1, 2, 3)}
    note = ", ".join(f"tier {tier}: {counts[tier]}" for tier in (0, 1, 2, 3))
    return errors, note


def check_no_std(repo: Repo, build=True):
    errors, names = [], []
    for crate_dir, pkg in repo.packages().items():
        if repo.flag(crate_dir, "std"):
            continue
        names.append(pkg["name"])
        for root in repo.roots(pkg):
            if ["no_std"] not in crate_attributes(repo.tokens(root)):
                errors.append(f"{root}: needs an unconditional #![no_std]")
        for file in repo.rust_files(product_only=True):
            if not file.startswith(crate_dir + "/"):
                continue
            toks = repo.tokens(file)
            for a, b, c in zip(toks, toks[1:], toks[2:]):
                # This target has a std, so the build below would accept it.
                if (is_word(a, "extern") and is_word(b, "crate")
                        and c[1] not in ("alloc", "core", "self")):
                    errors.append(f"{file}:{c[2]}: extern crate {c[1]}")
        if build:
            r = cargo(["build", "--locked", "--target", WASM_TARGET,
                       "-p", pkg["name"]], repo.root / crate_dir)
            if r.returncode:
                errors.append(f"{pkg['name']} does not build for {WASM_TARGET}:\n"
                              + r.stderr.strip())
    return errors, f"{', '.join(names)} built for {WASM_TARGET}" if build else ""


def check_forbid_unsafe(repo: Repo):
    errors, n = [], 0
    for crate_dir, pkg in repo.packages().items():
        if repo.flag(crate_dir, "unsafe"):
            continue
        for root in repo.roots(pkg):
            n += 1
            if not any(a[0] == "forbid" and "unsafe_code" in a
                       for a in crate_attributes(repo.tokens(root)) if a):
                errors.append(f"{root}: needs an unconditional #![forbid(unsafe_code)]")
    return errors, f"{n} crate roots"


INTERIOR_MUTABLE = {
    "Cell", "RefCell", "UnsafeCell", "SyncUnsafeCell", "OnceCell", "LazyCell",
    "OnceLock", "LazyLock", "Once", "Lazy", "Mutex", "RwLock", "ReentrantLock",
    "Condvar", "Barrier",
}
PLAIN_TYPES = {
    "bool", "char", "str", "f32", "f64", "fn", "Option", "Result",
    *(s + w for s in "iu" for w in ("8", "16", "32", "64", "128", "size")),
}
NOT_ALLOWED_IN_STATIC = {"*": "raw pointer", "$": "macro variable"}


def use_aliases(toks) -> dict[str, set[str]]:
    """`use path::Name as Alias` -> {Alias: {Name}}."""
    aliases: dict[str, set[str]] = {}
    in_use = False
    for a, b, c in zip(toks, toks[1:], toks[2:]):
        in_use = is_word(a, "use") or in_use and a[1] != ";"
        if in_use and is_word(b, "as"):
            aliases.setdefault(c[1], set()).add(a[1])
    return aliases


def type_definitions(toks) -> dict[str, set[str]]:
    """struct, enum, union and type names -> identifiers in the definition."""
    defs: dict[str, set[str]] = {}
    for i, tok in enumerate(toks[:-1]):
        if tok[0] != "ident" or toks[i + 1][0] != "ident":
            continue
        if tok[1] not in ("struct", "enum", "union", "type"):
            continue
        used, depth = defs.setdefault(toks[i + 1][1], set()), 0
        for kind, text, _ in toks[i + 2:]:
            if kind == "ident":
                used.add(text)
            depth += {"{": 1, "(": 1, "[": 1, "}": -1, ")": -1, "]": -1}.get(text, 0)
            if depth < 0 or depth == 0 and text in (";", "}"):
                break
    return defs


def static_type(toks, i):
    """Tokens of the type that starts at i, up to `=` or `;`."""
    out, depth = [], 0
    for tok in toks[i:]:
        depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(tok[1], 0)
        if depth < 0 or depth == 0 and tok[1] in ("=", ";"):
            break
        out.append(tok)
    return out


ALLOCATOR_EXEMPTION_FILE = "rust/host-web/src/wasm.rs"
ALLOCATOR_EXEMPTION_NAME = "HEAP"


def check_no_globals(repo: Repo):
    # Legacy guest crates are the sanctioned exception: a QVM guest
    # has no caller to own state and vmMain is re-entrant, so the
    # runtime provides exactly one interior-mutable state cell per
    # guest (guest/README.md, "State ownership and re-entrancy").
    # The exemption names those crates in guardrails.toml
    # (legacy_guest = true); it is not a directory prefix, so a new
    # SDK game crate gets the full rule wherever it lives, and so
    # does any other crate under guest/.
    legacy = tuple(c["path"] + "/" for c in repo.crates.values()
                   if c.get("legacy_guest"))
    files = [f for f in repo.rust_files(product_only=True)
             if not f.startswith(legacy)]
    defs: dict[str, set[str]] = {}
    aliases: dict[str, set[str]] = {}
    consts = set()
    for file in files:
        toks = repo.tokens(file)
        for name, used in type_definitions(toks).items():
            defs.setdefault(name, set()).update(used)
        for name, originals in use_aliases(toks).items():
            aliases.setdefault(name, set()).update(originals)
        consts |= {b[1] for a, b, c in zip(toks, toks[1:], toks[2:])
                   if is_word(a, "const") and b[0] == "ident" and c[1] == ":"}

    def mutable(name):
        return name in INTERIOR_MUTABLE or name.startswith("Atomic")

    def known(name):
        return (name in PLAIN_TYPES or name in defs or name in consts
                or name.startswith("NonZero")
                or name in aliases and all(o != name and known(o) for o in aliases[name]))
    tainted: set[str] = set()
    while True:  # a type that contains a mutable type is mutable
        more = {n for n, used in [*defs.items(), *aliases.items()] if n not in tainted
                and any(mutable(u) or u in tainted for u in used)}
        if not more:
            break
        tainted |= more

    errors, count, exemptions = [], 0, 0
    exemption_seen = False
    for file in files:
        toks = repo.tokens(file)
        for i, tok in enumerate(toks):
            where = f"{file}:{tok[2]}"
            after = [t[1] for t in toks[i + 1:i + 3]]
            if tok[0] == "ident" and tok[1] in ("thread_local", "lazy_static") \
                    and after[:1] == ["!"]:
                errors.append(f"{where}: {tok[1]}!")
            # The scan has to see every product source file.
            if is_word(tok, "include") and after[:1] == ["!"]:
                errors.append(f"{where}: include! hides code from these checks")
            if (is_word(tok, "path") and after[:1] == ["="]
                    and toks[i - 1][1] in ("[", ",")):
                errors.append(f"{where}: #[path] hides code from these checks")
            if not is_word(tok, "static"):
                continue
            count += 1
            if after[:1] == ["mut"]:
                errors.append(f"{where}: static mut")
                continue
            if after[1:] != [":"]:
                errors.append(f"{where}: cannot read this static's type")
                continue
            # The one named exemption: GlobalAlloc is static by
            # language design, so the wasm heap cannot be
            # handle-based. File, name, and count are all exact;
            # a second HEAP here, HEAP anywhere else, and every
            # other interior-mutable static still reject. Only
            # the interior-mutability finding is exempted, so a
            # raw pointer or unreadable type in HEAP still fails.
            exempt = (file == ALLOCATOR_EXEMPTION_FILE
                      and after[0] == ALLOCATOR_EXEMPTION_NAME
                      and not exemption_seen)
            if file == ALLOCATOR_EXEMPTION_FILE \
                    and after[0] == ALLOCATOR_EXEMPTION_NAME:
                exemption_seen = True
            exemption_used = False
            ty = static_type(toks, i + 3)
            for j, (kind, text, _) in enumerate(ty):
                if text in NOT_ALLOWED_IN_STATIC:
                    problem = NOT_ALLOWED_IN_STATIC[text]
                elif kind != "ident" or [t[1] for t in ty[j + 1:j + 3]] == [":", ":"]:
                    continue
                elif mutable(text) or text in tainted:
                    if exempt:
                        exemption_used = True
                        continue
                    problem = f"{text} is interior-mutable"
                elif known(text):
                    continue
                else:
                    problem = f"cannot tell whether {text} is immutable; use a const"
                errors.append(f"{where}: static {after[0]}: {problem}")
            if exemption_used:
                exemptions += 1
    return errors, (f"{len(files)} files, {count} statics, "
                    f"{exemptions} allocator exemption"
                    f"{'s' if exemptions != 1 else ''}")


FFI_WORDS = {"no_mangle", "export_name", "link_name", "link_section",
             "global_asm", "naked"}


def check_ffi_in_place(repo: Repo):
    errors, files = [], repo.rust_files()
    allowed = tuple(c["path"] + "/" for c in repo.crates.values() if c.get("unsafe"))
    for file in files:
        if file.startswith(allowed):
            continue
        toks = repo.tokens(file)
        for tok, after in zip(toks, toks[1:] + [("", "", 0)]):
            if is_word(tok, "extern") and not is_word(after, "crate"):
                errors.append(f"{file}:{tok[2]}: extern {after[1]}")
            elif tok[0] == "ident" and tok[1] in FFI_WORDS:
                errors.append(f"{file}:{tok[2]}: {tok[1]}")
    return errors, f"{len(files)} files"


DEPENDENCY_COLUMNS = ("crate", "version", "why it is hard to write", "Wasm without JS",
                      "measured size", "transitive dependencies", "license")


def check_dependencies_approved(repo: Repo):
    text = (repo.root / "rust/DEPENDENCIES.md").read_text()
    errors, approved, locked = [], set(), set()
    for row in re.findall(r"^\|(\s*`.*)\|\s*$", text, re.M):
        cells = [c.strip().strip("`") for c in row.split("|")]
        if len(cells) != len(DEPENDENCY_COLUMNS) or not all(cells):
            errors.append(f"rust/DEPENDENCIES.md: {cells[0]} needs all of: "
                          + ", ".join(DEPENDENCY_COLUMNS))
        else:
            approved.add((cells[0], cells[1]))
    local = {p["name"] for p in repo.packages().values()}
    locks = git_files(repo.root, "Cargo.lock", "*/Cargo.lock")
    for lock in locks:
        with open(repo.root / lock, "rb") as f:
            for pkg in tomllib.load(f).get("package", []):
                source = pkg.get("source")
                if source is None and pkg["name"] in local:
                    continue
                locked.add((pkg["name"], pkg["version"]))
                if source != "registry+https://github.com/rust-lang/crates.io-index":
                    errors.append(f"{lock}: {pkg['name']} does not come from crates.io")
    errors += [f"{n} {v} is locked but not in rust/DEPENDENCIES.md"
               for n, v in sorted(locked - approved)]
    errors += [f"{n} {v} is in rust/DEPENDENCIES.md but not locked"
               for n, v in sorted(approved - locked)]
    return errors, f"{len(locked)} third-party packages in {len(locks)} lock files"


def check_no_banned_crates(repo: Repo):
    banned = repo.policy["dependencies"]["banned"]
    errors, locks = [], git_files(repo.root, "Cargo.lock", "*/Cargo.lock")
    for lock in locks:
        with open(repo.root / lock, "rb") as f:
            names = {p["name"] for p in tomllib.load(f).get("package", [])}
        for name in sorted(names):
            hit = next((b for b in banned if fnmatch.fnmatchcase(
                name.lower().replace("_", "-"), b.replace("_", "-"))), None)
            if hit:
                errors.append(f"{lock}: {name} is banned by {hit!r} in rust/guardrails.toml")
    return errors, f"{len(banned)} patterns, {len(locks)} lock files"


def check_checks_have_teeth(repo: Repo):
    """By convention a deterministic check proves itself under
    --negative-test, where it injects a fault and fails unless the fault is
    caught. The gate runs "commands" of check.json when the diff
    touches the check's declared "paths", and "sweep_commands" in
    the sweep and when the check is added or changed;
    this checks that one of them includes that run."""
    base, errors = repo.root / "harness/checks", []
    spec_name = "check.json"
    if not base.is_dir():  # pre-rename tree replayed under this gate
        base, spec_name = repo.root / "harness/oracles", "oracle.json"
    dirs = [d for d in sorted(base.glob("*")) if d.is_dir() and d.name != "__pycache__"]
    if not dirs:
        errors.append("harness/checks has no checks")
    for d in dirs:
        try:
            spec = json.loads((d / spec_name).read_text())
            commands = spec["commands"] + spec.get("sweep_commands", [])
            negative = [c for c in commands if "--negative-test" in c]
            scripts = [a for c in negative for a in c if a.endswith(".py")]
        except (OSError, ValueError, KeyError, TypeError) as e:
            errors.append(f"{d.name}: no usable {spec_name} ({type(e).__name__}: {e})")
            continue
        if not scripts:
            errors.append(f"{d.name}: no command in {spec_name} runs a script "
                          "with --negative-test")
        for s in scripts:
            if not (d / s).is_file() or "--negative-test" not in (d / s).read_text():
                errors.append(f"{d.name}: {s} does not implement --negative-test")
        readme = d / "README.md"
        if not readme.is_file() or not re.search("negative[ -]test", readme.read_text(), re.I):
            errors.append(f"{d.name}: README.md does not document the negative test")
    return errors, ", ".join(d.name for d in dirs)


def binder_features(repo: Repo) -> set[str]:
    """Feature names binder/Cargo.toml declares."""
    path = repo.root / "binder/Cargo.toml"
    if not path.is_file():
        return set()
    with open(path, "rb") as f:
        return set(tomllib.load(f).get("features", {}))


def check_manifests(repo: Repo):
    """Form of seams.toml and retired.toml; `harness` checks they are true."""
    errors, seen = [], set()
    seams = repo.toml_list("binder/seams.toml", "seam")
    features = binder_features(repo)
    for s in seams:
        name = s.get("symbol", "?")
        if set(s) - {"unlinked_until", "feature"} != {"symbol", "direction",
                                            "kind", "callers", "pointers",
                                            "removed_by"}:
            errors.append(f"seam {name}: wrong set of fields")
            continue
        if "feature" in s and s["feature"] not in features:
            # A feature seam exists only in builds with that binder
            # feature on (cbot: IDT3_CBOT=1 profiling builds). Naming
            # a feature the binder does not have would make the seam
            # unconditionally absent and the harness check vacuous.
            errors.append(f"seam {name}: feature {s['feature']!r} is not "
                          "a binder Cargo feature")
        if "unlinked_until" in s:
            # Declared seam whose C caller is dead, so the linker GCs
            # it out of the product. Allowed only with an expiry: by
            # then it must be retired or re-linked (harness check).
            try:
                date.fromisoformat(s["unlinked_until"])
            except (TypeError, ValueError):
                errors.append(f"seam {name}: unlinked_until is not a "
                              "YYYY-MM-DD date")
            if s["direction"] != "c-to-rust":
                errors.append(f"seam {name}: unlinked_until only makes "
                              "sense for c-to-rust seams")
        if name in seen:
            errors.append(f"seam {name}: listed twice")
        seen.add(name)
        if s["kind"] not in ("contract", "seam"):
            errors.append(f"seam {name}: kind {s['kind']!r} must be contract or seam")
        if s["direction"] not in ("c-to-rust", "rust-to-c"):
            errors.append(f"seam {name}: direction {s['direction']!r}")
        if not s["callers"] or not s["removed_by"]:
            errors.append(f"seam {name}: callers and removed_by must not be empty")
        if any(set(p) != {"name", "owner", "lifetime"} for p in s["pointers"]):
            errors.append(f"seam {name}: a pointer needs name, owner, lifetime")
    retired = repo.toml_list("binder/retired.toml", "retired")
    for r in retired:
        name = r.get("symbol", r.get("source", "?"))
        if "check" not in r and "oracle" in r:  # pre-rename tree
            r = dict(r)
            r["check"] = r.pop("oracle")
        if set(r) | {"symbol", "scope"} != {"symbol", "source", "slice",
                                              "check", "scope"}:
            errors.append(f"retired {name}: wrong set of fields")
            continue
        # scope = "product": retired from the shipped raw product
        # at the entry flip, retained in the harness/reference
        # build. Product mode proves absence in the product map;
        # harness mode proves presence in the harness map, so the
        # reference leg cannot silently vanish either. No scope:
        # retired everywhere, absent from the harness map and
        # present in the all-C reference map.
        if r.get("scope") not in (None, "product"):
            errors.append(f"retired {name}: scope {r['scope']!r} "
                          "must be \"product\" or absent")
        if not re.fullmatch(r"engine/.+\.c", r["source"]):
            errors.append(f"retired {name}: source must be a C file in engine/")
        if not r["slice"]:
            errors.append(f"retired {name}: slice must not be empty")
        if not r["check"] or not (
                (repo.root / "harness/checks" / r["check"]
                 / "check.json").is_file()
                or (repo.root / "harness/oracles" / r["check"]
                    / "oracle.json").is_file()):
            errors.append(f"retired {name}: no check {r['check']!r}")
    gated = sum(1 for s in seams if "feature" in s)
    note = f"{len(seams)} seams"
    if gated:
        note += f" ({gated} feature-gated)"
    return errors, f"{note}, {len(retired)} retired"


TARGET_IMPORT_GROUPS = {"log", "clock", "random", "gl", "audio",
                        "storage", "net", "host"}


def check_target_imports(repo: Repo):
    """Form of rust/host-imports-target.txt, the product import
    contract: grouped module.name lines, known groups only, no
    duplicates, and the gl group matching the binder GL surface,
    the harness build's direct _gl imports, and the raw product
    declarations in rust/host-web/src/gl_imports.rs exactly.
    Product mode judges the shipped module's imports as a subset
    of this list; the non-gl names are declared contract the
    module may not import yet.
    """
    path = repo.root / "rust/host-imports-target.txt"
    if not path.exists():
        return ["rust/host-imports-target.txt is missing"], ""
    errors, seen, gl_target = [], set(), set()
    for line in path.read_text().splitlines():
        entry = line.split("#")[0].strip()
        if not entry:
            continue
        if entry in seen:
            errors.append(f"host-imports-target: {entry} listed twice")
        seen.add(entry)
        group, dot, name = entry.partition(".")
        if not dot or not name or "." in name:
            errors.append(f"host-imports-target: {entry!r} is not "
                          "module.name")
            continue
        if group not in TARGET_IMPORT_GROUPS:
            errors.append(f"host-imports-target: {entry} is in "
                          f"unknown group {group!r}")
        if group == "gl":
            gl_target.add(name)
    gl_seams = {s["symbol"] for s in repo.toml_list("binder/seams.toml",
                                                     "seam")
                if s["symbol"].startswith("gl")}
    imports_path = repo.root / "rust/wasm-imports.txt"
    gl_current = set()
    if imports_path.exists():
        gl_current = {entry[1:] for entry in
                      (line.split("#")[0].strip()
                       for line in imports_path.read_text().splitlines())
                      if entry.startswith("_gl")}
    for name in sorted(gl_seams - gl_target):
        errors.append(f"host-imports-target: gl.{name} is a binder "
                      "GL seam but not in the target allowlist")
    for name in sorted(gl_target - gl_seams):
        errors.append(f"host-imports-target: gl.{name} is in the "
                      "target allowlist but is not a binder GL seam")
    if gl_current:
        for name in sorted(gl_current - gl_target):
            errors.append(f"host-imports-target: gl.{name} is "
                          "imported today as _" + name + " but not "
                          "in the target allowlist")
        for name in sorted(gl_target - gl_current):
            errors.append(f"host-imports-target: gl.{name} is in "
                          "the target allowlist but not imported "
                          "today; the rename must not invent calls")
    gl_declared = set()
    gl_path = repo.root / "rust/host-web/src/gl_imports.rs"
    if gl_path.is_file():
        gl_declared = set(re.findall(r"\bfn\s+(gl[A-Z]\w*)\s*\(",
                                     gl_path.read_text()))
    elif gl_target:
        errors.append("rust/host-web/src/gl_imports.rs is missing")
    for name in sorted(gl_declared - gl_target):
        errors.append(f"host-imports-target: gl.{name} is declared "
                      "in gl_imports.rs but not in the target "
                      "allowlist")
    for name in sorted(gl_target - gl_declared):
        errors.append(f"host-imports-target: gl.{name} is in the "
                      "target allowlist but not declared in "
                      "gl_imports.rs")
    note = f"{len(seen)} target imports, {len(gl_target)} gl"
    return errors, note


def check_deterministic_float(repo: Repo):
    """Disallow hardware-dependent float ops and arch intrinsics.

    `mul_add` (hardware FMA) differs across CPUs and wasm hosts and is
    rejected in all product Rust files (paired with rust/clippy.toml
    for type-checked workspace checks). `core::arch` and `std::arch`
    include safe wasm32 SIMD intrinsics that `#![forbid(unsafe_code)]`
    does not block; they are rejected in every crate without
    `unsafe = true` (which includes all Tier 0 and non-legacy Tier 1
    SDK crates, plus safe Tier 2 engine crates).
    """
    errors, files = [], repo.rust_files(product_only=True)
    arch_allowed = tuple(
        c["path"] + "/" for c in repo.crates.values() if c.get("unsafe")
    )
    for file in files:
        toks = repo.tokens(file)
        allow_arch = file.startswith(arch_allowed)
        n = len(toks)
        for i, tok in enumerate(toks):
            where = f"{file}:{tok[2]}"
            if is_word(tok, "mul_add"):
                prev = toks[i - 1][1] if i > 0 else ""
                prev2 = [t[1] for t in toks[i - 2:i]] if i >= 2 else []
                if prev == "." or prev2 == [":", ":"]:
                    errors.append(
                        f"{where}: mul_add is disallowed; hardware FMA "
                        "differs across CPUs and wasm hosts"
                    )
            if allow_arch:
                continue
            if (tok[0] == "ident" and tok[1] in ("core", "std")
                    and i + 3 < n
                    and toks[i + 1][1] == ":" and toks[i + 2][1] == ":"):
                nxt = toks[i + 3]
                if is_word(nxt, "arch"):
                    errors.append(
                        f"{where}: {tok[1]}::arch is disallowed outside "
                        "unsafe-exempt crates"
                    )
                elif nxt[1] == "{":
                    # Grouped import: use core::{..., arch, ...};
                    depth, j = 1, i + 4
                    while j < n and depth > 0:
                        t = toks[j]
                        if t[1] == "{":
                            depth += 1
                        elif t[1] == "}":
                            depth -= 1
                        elif (depth == 1 and is_word(t, "arch")
                              and toks[j - 1][1] in ("{", ",")):
                            errors.append(
                                f"{file}:{t[2]}: {tok[1]}::arch is disallowed "
                                "outside unsafe-exempt crates"
                            )
                        j += 1
    return errors, f"{len(files)} product files"


def check_cbot_default_off(repo: Repo):
    """Cbot is a profiling instrument, never a default feature.

    Dependency direction allows runtime -> cbot regardless of
    features, so the feature graph itself needs this leg: no
    default feature in host-web, engine, runtime, binder, or any
    listed policy crate may enable cbot directly or transitively.
    Engine is listed explicitly because host-web reaches
    runtime/cbot through its forwarding feature once that crate
    exists; absent manifests are skipped cleanly.
    """
    errors = []
    manifests = [
        "rust/host-web/Cargo.toml",
        "rust/engine/Cargo.toml",
        "rust/runtime/Cargo.toml",
        "binder/Cargo.toml",
    ]
    seen_manifests = set(manifests)
    for crate in sorted(repo.crates.values(), key=lambda c: c["path"]):
        rel = f"{crate['path']}/Cargo.toml"
        if rel not in seen_manifests:
            seen_manifests.add(rel)
            manifests.append(rel)
    for rel in manifests:
        path = repo.root / rel
        if not path.is_file():
            continue
        with open(path, "rb") as f:
            features = tomllib.load(f).get("features", {})
        seen, stack = set(), list(features.get("default", []))
        while stack:
            entry = stack.pop()
            if entry == "cbot" or entry == "dep:cbot" or entry.endswith("/cbot"):
                errors.append(f"{rel}: default features enable cbot "
                              f"through {entry!r}; cbot is profiling-only")
                break
            name = entry.removeprefix("dep:")
            if name in features and name not in seen:
                seen.add(name)
                stack.extend(features[name])
    return errors, "cbot off by default"


# ----------------------------------------------------------- artifact checks

RUST_ARCHIVE = "libidt3_binder.a("
LINKER_SYMBOLS = {"__indirect_function_table", "__stack_pointer",
                  "__linear_memory", "__memory_base", "__table_base"}


def library_symbols(lib: Path, nm: str) -> tuple[set[str], set[str]]:
    """(exported, imported) symbols of a static library."""
    r = subprocess.run([nm, "--extern-only", str(lib)], capture_output=True, text=True)
    if r.returncode:
        raise CheckError(f"{nm} {lib}: {r.stderr.strip()}")
    exported, imported = set(), set()
    for line in r.stdout.splitlines():
        m = re.fullmatch(r"\s*(?:[0-9a-f]+\s+)?([A-Za-z])\s+(\S+)", line)
        if m:
            (imported if m[1] in "Uwv" else exported).add(m[2])
    return exported, imported - exported - LINKER_SYMBOLS


def unknown_features(seams, features) -> list[str]:
    """--feature names no seam declares: a typo would silently judge
    the wrong build configuration, so it is an error, not a no-op."""
    declared = {s["feature"] for s in seams if "feature" in s}
    return [f"--feature {f}: no seam in seams.toml declares it"
            for f in sorted(set(features) - declared)]


def check_seams_declared(repo: Repo, lib: Path, nm: str, features=()):
    seams = repo.toml_list("binder/seams.toml", "seam")
    errors = unknown_features(seams, features)
    declared = {"c-to-rust": set(), "rust-to-c": set()}
    gated_off = {"c-to-rust": {}, "rust-to-c": {}}
    for s in seams:
        if "feature" in s and s["feature"] not in features:
            gated_off.setdefault(s["direction"], {})[s["symbol"]] = s["feature"]
        else:
            declared.setdefault(s["direction"], set()).add(s["symbol"])
    exported, imported = library_symbols(lib, nm)
    for have, direction, word in ((exported, "c-to-rust", "exported"),
                                  (imported, "rust-to-c", "imported")):
        # A feature seam in a build without its feature is the
        # distribution leak this check exists to catch (cbot in a
        # shipped client); name it as such, not as undeclared.
        errors += [f"{s} is a feature {gated_off[direction][s]!r} seam "
                   f"but is {word} in a build without that feature"
                   for s in sorted(have & gated_off[direction].keys())]
        errors += [f"{s} is {word} but not a {direction} seam in seams.toml"
                   for s in sorted(have - declared[direction]
                                   - gated_off[direction].keys())]
        errors += [f"{s} is a {direction} seam in seams.toml but not {word}"
                   for s in sorted(declared[direction] - have)]
    absent = sum(len(v) for v in gated_off.values())
    note = f"{len(exported)} exported, {len(imported)} imported"
    if absent:
        note += f", {absent} feature seam(s) gated off in this configuration"
    return errors, note


def read_link_map(path: Path) -> dict[str, set[str]]:
    """Symbol -> objects that define it, from a wasm-ld map. The map is
    written before wasm-opt inlines, so it lists all that was linked."""
    if not path.is_file():
        raise CheckError(f"{path} is missing")
    symbols: dict[str, set[str]] = {}
    for line in path.read_text().splitlines():
        m = re.fullmatch(r"\s*\S+\s+[0-9a-f]+\s+[0-9a-f]+\s+(\S.*):\((.+)\)", line)
        if m:
            name = re.sub(r"^\.(bss|data|rodata|tdata|tbss)\.", "", m[2])
            # LLVM appends .123 or .llvm.123 to copies of private symbols.
            symbols.setdefault(name.split(".")[0], set()).add(m[1])
    if not symbols:
        raise CheckError(f"{path} is not a wasm-ld map")
    return symbols


def check_retired(repo: Repo, map_path: Path, reference_path: Path,
                  features=()):
    product, errors = read_link_map(map_path), []
    seams = repo.toml_list("binder/seams.toml", "seam")
    errors += unknown_features(seams, features)
    # Also shows that this is the map of a product that links our library.
    unlinked_allowed = 0
    feature_absent = 0
    for s in seams:
        if "feature" in s and s["feature"] not in features:
            # Declared but gated off in this build (cbot in a
            # distribution build): absence is required, not excused.
            # Linked anyway means the feature leaked into a build
            # that must not carry it.
            if any(RUST_ARCHIVE in o
                   for o in product.get(s["symbol"], ())):
                errors.append(
                    f"seam {s['symbol']} is a feature {s['feature']!r} "
                    "seam but is linked into a build without that feature")
            else:
                feature_absent += 1
            continue
        if s["direction"] == "c-to-rust" and not any(
                RUST_ARCHIVE in o for o in product.get(s["symbol"], ())):
            until = s.get("unlinked_until")
            if until and date.fromisoformat(until) >= date.today():
                unlinked_allowed += 1
                continue
            if until:
                errors.append(f"seam {s['symbol']} is not linked into "
                              f"the product and its unlinked_until "
                              f"{until} has expired; retire or re-link it")
            else:
                errors.append(f"seam {s['symbol']} is not linked into "
                              "the product")
    retired = repo.toml_list("binder/retired.toml", "retired")
    if not retired:
        note = "VACUOUS: binder/retired.toml is empty, no C replaced yet"
        if unlinked_allowed:
            note += f", {unlinked_allowed} unlinked seam(s) within expiry"
        if feature_absent:
            note += f", {feature_absent} feature seam(s) absent as required"
        return errors, note
    if not reference_path.is_file():
        raise CheckError(f"{reference_path} is missing; run tools/build-reference-map.sh")
    reference = read_link_map(reference_path)

    for r in retired:
        source = "/" + r["source"].removeprefix("engine/") + ".o"

        def from_source(objects):
            return {o for o in objects if o.endswith((source, source + ")"))}
        if r.get("scope") == "product":
            # Retired from the product only: the harness build is
            # the retained reference and must still link it.
            # Absence from the shipped product is judged in
            # product mode against the product linker map.
            if not any(from_source(o) for o in product.values()):
                errors.append(f"{r['source']} is product-retired but "
                              "not linked into the harness reference")
            continue
        symbol = r.get("symbol")
        if symbol is None:
            if not any(from_source(o) for o in reference.values()):
                errors.append(f"{r['source']} is not in the reference build")
            left = sorted(s for s, o in product.items() if from_source(o))
            if left:
                errors.append(f"{r['source']} is still linked: {', '.join(left[:5])}")
            continue
        before = reference.get(symbol, set())
        if not from_source(before):
            errors.append(f"{symbol} ({r['source']}) is not in the reference build")
        # Rust may export the same name, and an unrelated C file may have a
        # static of that name, but only if the reference has it too.
        unrelated = before - from_source(before)
        left = {o for o in product.get(symbol, ()) if RUST_ARCHIVE not in o} - unrelated
        if left:
            errors.append(f"{symbol} is still linked from {', '.join(sorted(left))}")
    note = f"{len(retired)} entries"
    if unlinked_allowed:
        note += f", {unlinked_allowed} unlinked seam(s) within expiry"
    if feature_absent:
        note += f", {feature_absent} feature seam(s) absent as required"
    return errors, note


def check_size(repo: Repo, wasm: Path, mode: str = "harness"):
    """Report shipped-file sizes. Ryan nuked the size ceiling
    2026-12-24: size is trend signal, never a failing guardrail."""
    policy = repo.policy["size"]
    names = policy.get(mode) or policy.get("report") or []
    notes = []
    for name in names:
        size = (wasm.parent / name).stat().st_size
        notes.append(f"{name} {size:,} bytes")
    return [], "; ".join(notes)


def wasm_imports(path: Path) -> list[tuple[str, str, str]]:
    """(kind, module, name) for every import of a Wasm module."""
    data, pos = path.read_bytes(), 8
    if data[:8] != b"\0asm\1\0\0\0":
        raise CheckError(f"{path} is not a Wasm module")

    def leb():
        nonlocal pos
        value = shift = 0
        while True:
            byte = data[pos]
            pos += 1
            value |= (byte & 0x7F) << shift
            shift += 7
            if byte < 0x80:
                return value

    def name():
        nonlocal pos
        n = leb()
        pos += n
        return data[pos - n:pos].decode()

    def limits():
        flags = leb()
        leb()
        if flags & 1:
            leb()
        if flags & 8:
            leb()  # custom page size

    imports = []
    try:
        while pos < len(data):
            section, size = leb(), leb()
            if section != 2:
                pos += size
                continue
            for _ in range(leb()):
                module, field, kind = name(), name(), leb()
                if kind == 0:
                    leb()
                elif kind == 1:
                    pos += 1
                    limits()
                elif kind == 2:
                    limits()
                elif kind == 3:
                    pos += 2
                elif kind == 4:
                    pos += 1
                    leb()
                else:
                    raise CheckError(f"{path}: unknown import kind {kind}")
                imports.append((("func", "table", "memory", "global", "tag")[kind],
                                module, field))
    except (IndexError, UnicodeDecodeError) as e:
        raise CheckError(f"{path}: malformed ({e})") from None
    return imports


def host_imports(wasm: Path) -> set[str]:
    """Readable names of the imports. Emscripten shortens them to `a.ib`;
    its JS file says which host function each one is."""
    names, js = {}, wasm.with_suffix(".js")
    if js.is_file():
        tables = re.findall(r"\bwasmImports\s*=\s*\{([^{}]*)\}", js.read_text())
        if len(tables) != 1:
            raise CheckError(f"{js}: expected one plain wasmImports table, "
                             f"found {len(tables)}")
        for entry in filter(None, (e.strip() for e in tables[0].split(","))):
            m = re.fullmatch(r"""(["']?)([\w$]+)\1(?:\s*:\s*([\w$]+))?""", entry)
            if not m:
                raise CheckError(f"{js}: cannot read wasmImports entry {entry!r}")
            names[m[2]] = m[3] or m[2]
    return {names.get(field, f"{module}.{field}") if kind == "func"
            else f"{kind} {module}.{field}"
            for kind, module, field in wasm_imports(wasm)}


IMPORTS_HEADER = """\
# Host functions the harness build imports, one per line. Must match it
# exactly. The goal is to shorten this list; a new entry needs a reason in
# the commit message.
# Regenerate: python3 tools/check-rust-guardrails.py harness --write-imports
"""


def check_imports(repo: Repo, wasm: Path):
    text = (repo.root / "rust/wasm-imports.txt").read_text()
    allowed = {s for s in (line.split("#")[0].strip() for line in text.splitlines()) if s}
    actual = host_imports(wasm)
    errors = [f"{s} is imported but not in rust/wasm-imports.txt"
              for s in sorted(actual - allowed)]
    errors += [f"{s} is in rust/wasm-imports.txt but not imported"
               for s in sorted(allowed - actual)]
    return errors, f"{len(actual)} imports"

def check_product_imports(repo: Repo, wasm: Path):
    """Shipped raw module imports: subset of the target contract.

    Subset, not equality: the non-gl target names are declared
    contract the module legitimately does not import yet. Any
    import outside the list, and any non-function import, fails.
    """
    text = (repo.root / "rust/host-imports-target.txt").read_text()
    allowed = {s for s in (line.split("#")[0].strip()
                           for line in text.splitlines()) if s}
    errors, actual = [], set()
    for kind, module, field in wasm_imports(wasm):
        name = f"{module}.{field}"
        if kind != "func":
            errors.append(f"{kind} {name} is imported; the product "
                          "imports functions only")
        elif name not in allowed:
            errors.append(f"{name} is imported but not in "
                          "rust/host-imports-target.txt")
        else:
            actual.add(name)
    return errors, f"{len(actual)} imports, subset of {len(allowed)} target"


CBOT_MARKERS = (b"cl_cbot", b"cl_cbot_seed", b"cl_cbot_debug",
                b"harness_cbot_fault", b"CBOT active")


def check_product_cbot_absent(repo: Repo, wasm: Path):
    """Distribution product carries no cbot instrument markers.

    Exact markers only: a loose cbot substring search
    false-positives on BOTLIB_AI_* names. The IDT3_CBOT=1
    positive control is evidence run by hand, never a
    distribution build.
    """
    data = wasm.read_bytes()
    errors = [f"cbot marker {marker.decode()!r} is in {wasm.name}; "
              "distribution builds must not carry cbot"
              for marker in CBOT_MARKERS if marker in data]
    return errors, "no cbot markers"


def check_product_retired(repo: Repo, map_path: Path):
    """Retired C is absent from the shipped raw product.

    The product linker map (tools/build.sh writes
    build/host_web.map) names every linked object. Every object
    must be a Rust codegen unit or the linker internal object,
    and no retired source may appear. This is the product leg
    for scope = "product" retired entries and a second leg for
    the rest; harness mode judges the harness map.
    """
    product = read_link_map(map_path)
    errors = []
    objects = {o for objs in product.values() for o in objs}
    for o in sorted(objects):
        inner = o.rsplit("(", 1)[-1].rstrip(")")
        if o != "<internal>" and not inner.endswith(".rcgu.o"):
            errors.append(f"non-Rust object linked into the product: {o}")
    for r in repo.toml_list("binder/retired.toml", "retired"):
        source = "/" + r["source"].removeprefix("engine/") + ".o"
        left = sorted(s for s, objs in product.items()
                      if any(o.endswith((source, source + ")"))
                             for o in objs))
        if left:
            errors.append(f"{r['source']} is still linked into the "
                          f"product: {', '.join(left[:5])}")
    retired = repo.toml_list("binder/retired.toml", "retired")
    return errors, f"{len(retired)} retired absent, {len(objects)} objects"


# ---------------------------------------------------------------------- main

def run(checks) -> int:
    failed = 0
    for title, check, *args in checks:
        try:
            errors, note = check(*args)
        except (CheckError, OSError, tomllib.TOMLDecodeError) as e:
            errors, note = [str(e)], ""
        failed += bool(errors)
        print(f"{'FAIL' if errors else 'ok  '} {title}" + (f": {note}" if note else ""))
        for e in errors:
            print("       " + e.replace("\n", "\n       "))
    print(f"check-rust-guardrails: {f'{failed} FAILED' if failed else 'ok'}")
    return 1 if failed else 0


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("mode", choices=("source", "product", "harness",
                                     "needs-reference"))
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    ap.add_argument("--wasm", type=Path,
                    help="default: dist/host_web.wasm for product, "
                         "dist-harness/ioquake3.wasm for harness; "
                         "the .js file is expected next to it")
    ap.add_argument("--map", type=Path,
                    help="product: default build/host_web.map; "
                         "harness: default build/ioquake3.map")
    ap.add_argument("--reference-map", type=Path,
                    help="harness: default build/reference.map")
    ap.add_argument("--binder-lib", type=Path,
                    help="harness: default build/rust/libidt3_binder.a")
    ap.add_argument("--nm", default="emnm")
    ap.add_argument("--write-imports", action="store_true",
                    help="harness only: accept current harness imports")
    ap.add_argument("--feature", action="append", default=[],
                    help="harness: extra binder feature the build had "
                         "on beyond the harness default (repeatable)")
    ap.add_argument("--without-feature", action="append", default=[],
                    help="harness: harness-default binder feature the "
                         "build had off, e.g. an IDT3_RUST_PC=0 escape "
                         "hatch (repeatable); its seams must be absent")
    args = ap.parse_args(argv)
    repo = Repo(args.root)
    root = repo.root

    if args.mode == "needs-reference":
        return 0 if repo.toml_list("binder/retired.toml", "retired") else 1
    if args.mode == "source":
        return run([
            ("policy paths exist", check_policy_paths, repo),
            ("dependency direction", check_dependency_direction, repo),
            ("sdk tiers", check_sdk_tiers, repo),
            ("systems are no_std", check_no_std, repo),
            ("unsafe code forbidden", check_forbid_unsafe, repo),
            ("no globals", check_no_globals, repo),
            ("FFI stays in place", check_ffi_in_place, repo),
            ("deterministic float and arch", check_deterministic_float, repo),
            ("dependencies approved", check_dependencies_approved, repo),
            ("no banned crates", check_no_banned_crates, repo),
            ("checks have teeth", check_checks_have_teeth, repo),
            ("binder manifests", check_manifests, repo),
            ("target host imports", check_target_imports, repo),
            ("cbot default off", check_cbot_default_off, repo),
        ])
    if args.mode == "product":
        if (args.feature or args.without_feature or args.write_imports
                or args.reference_map or args.binder_lib):
            ap.error("product mode takes no binder feature or "
                     "--write-imports options; those judge the harness build")
        wasm = args.wasm or root / "dist/host_web.wasm"
        return run([
            ("size report", check_size, repo, wasm, "product"),
            ("product imports", check_product_imports, repo, wasm),
            ("product cbot absent", check_product_cbot_absent, repo, wasm),
            ("product retired C absent", check_product_retired, repo,
             args.map or root / "build/host_web.map"),
        ])
    wasm = args.wasm or root / "dist-harness/ioquake3.wasm"
    if args.write_imports:
        (root / "rust/wasm-imports.txt").write_text(
            IMPORTS_HEADER + "".join(s + "\n" for s in sorted(host_imports(wasm))))
    # A typo here would silently judge the wrong configuration.
    bad = sorted(set(args.without_feature) - set(PRODUCT_FEATURES))
    if bad:
        ap.error(f"--without-feature {bad[0]}: not a harness-default "
                 f"feature {PRODUCT_FEATURES}")
    both = sorted(set(args.feature) & set(args.without_feature))
    if both:
        ap.error(f"--feature and --without-feature both name {both[0]}")
    features = tuple(f for f in PRODUCT_FEATURES
                     if f not in args.without_feature) + tuple(args.feature)
    return run([
        ("seams declared", check_seams_declared, repo,
         args.binder_lib or root / "build/rust/libidt3_binder.a", args.nm,
         features),
        ("retired C is gone", check_retired, repo,
         args.map or root / "build/ioquake3.map",
         args.reference_map or root / "build/reference.map",
         features),
        ("size report", check_size, repo, wasm, "harness"),
        ("host imports", check_imports, repo, wasm),
    ])

if __name__ == "__main__":
    sys.exit(main())
