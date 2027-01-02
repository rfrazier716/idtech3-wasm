#!/usr/bin/env python3
"""Guardrails for the Rust engine. Stdlib only.

  check-rust-guardrails.py source            needs cargo, no engine build
  check-rust-guardrails.py product           needs tools/build.sh output;
                                             judges dist/host_web.wasm
                                             imports, cbot absence, size,
                                             and C absence in
                                             build/host_web.map
Policy: rust/guardrails.toml, rust/DEPENDENCIES.md,
rust/host-imports-target.txt.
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
        self._resolve = {}  # package id -> resolve node, every workspace
        self._by_id = {}    # package id -> package, third-party included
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
                for node in (meta.get("resolve") or {}).get("nodes", []):
                    self._resolve[node["id"]] = node
                for pkg in meta["packages"]:
                    self._by_id[pkg["id"]] = pkg
                    if pkg["source"] is None:
                        path = self.rel(pkg["manifest_path"])
                        seen.add(path)
                        found[os.path.dirname(path)] = pkg
            if not found:
                raise CheckError("no Rust packages found")
            self._packages = found
        return self._packages

    def resolved(self, pkg) -> list[tuple[dict, list[str]]]:
        """Every package in pkg's resolved dependency graph, with the
        dependency kinds of the edge that first reached it. All targets
        count. pkg's own normal, build and dev edges count; below pkg
        only normal and build edges do, because a dependency's dev
        dependencies are not in pkg's graph."""
        self.packages()
        out, seen, stack = [], {pkg["id"]}, [pkg["id"]]
        while stack:
            at = stack.pop()
            node = self._resolve.get(at, {})
            for dep in node.get("deps", []):
                kinds = {k["kind"] or "normal" for k in dep.get("dep_kinds", [])}
                if at != pkg["id"]:
                    if kinds == {"dev"}:
                        continue
                    kinds.discard("dev")
                if dep["pkg"] in seen:
                    continue
                seen.add(dep["pkg"])
                stack.append(dep["pkg"])
                out.append((self._by_id[dep["pkg"]], sorted(kinds)))
        return out

    def crate_files(self, crate_dir: str) -> list[str]:
        """Product Rust files of the package in crate_dir, not of a
        package nested below it."""
        nested = [d + "/" for d in self.packages()
                  if d != crate_dir and d.startswith(crate_dir + "/")]
        return [f for f in self.rust_files(product_only=True)
                if f.startswith(crate_dir + "/") and not f.startswith(tuple(nested))]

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
        for dep in crate.get("deps", []) + crate.get("dev_deps", []):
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
            # `deps` grants normal and build edges; `dev_deps`
            # grants dev edges only, so a crate whose tests use a
            # sibling cannot quietly link it into the library.
            allowed = list(repo.crates[name].get("deps", []))
            if dep["kind"] == "dev":
                allowed += repo.crates[name].get("dev_deps", [])
            if repo.by_path.get(target) not in allowed:
                kind = f" ({dep['kind']} dependency)" if dep["kind"] else ""
                errors.append(f"{name} -> {repo.by_path.get(target, target)} "
                              f"is not an allowed edge{kind}")
    return errors, f"{len(repo.packages())} crates, {edges} edges"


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
    # Guest crates are the sanctioned exception: a QVM guest has no
    # caller to own state and vmMain is re-entrant, so the runtime
    # provides exactly one interior-mutable state cell per guest
    # (guest/README.md, "State ownership and re-entrancy"). Engine
    # crates keep the full rule.
    files = [f for f in repo.rust_files(product_only=True)
             if not f.startswith("guest/")]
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




TARGET_IMPORT_GROUPS = {"log", "clock", "random", "gl", "audio",
                        "storage", "net", "host"}


def check_target_imports(repo: Repo):
    """Form of rust/host-imports-target.txt, the product import
    contract: grouped module.name lines, known groups only, no
    duplicates, and the gl group matching the raw product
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


TEST_FEATURES = ("cbot", "harness")


def check_test_features_default_off(repo: Repo):
    """Test-only features are never default features.

    cbot (the client-side bot instrument) and harness (ledger,
    transcripts, virtual clock, network schedule, scenes, fault
    injection) exist for profiling and the debug build. Dependency
    direction allows runtime -> cbot regardless of features, so
    the feature graph itself needs this leg: no default feature in
    host-web or runtime may enable either, directly or
    transitively.
    """
    errors = []
    for rel in ("rust/host-web/Cargo.toml", "rust/runtime/Cargo.toml"):
        path = repo.root / rel
        if not path.is_file():
            continue
        with open(path, "rb") as f:
            features = tomllib.load(f).get("features", {})
        seen, stack = set(), list(features.get("default", []))
        while stack:
            entry = stack.pop()
            name = entry.removeprefix("dep:")
            test = next((f for f in TEST_FEATURES
                         if name == f or entry.endswith("/" + f)), None)
            if test:
                errors.append(f"{rel}: default features enable {test} "
                              f"through {entry!r}; {test} is test-only")
                break
            if name in features and name not in seen:
                seen.add(name)
                stack.extend(features[name])
    return errors, "cbot and harness off by default"


# --------------------------------------------------------------------- tiers
# rust/README.md, "Tiers"; policy in the [tier.*] tables and each
# crate's tier, game and side keys in rust/guardrails.toml.

GAME_SIDES = ("server", "client", "shared")


def check_tier_policy(repo: Repo):
    """The tier metadata is well formed.

    Every crate names a listed tier; tier deps name listed tiers;
    a reserved tier has no crate; game-tier crates name their game
    and a side, and no other crate does. The rules below read this
    metadata, so a typo here would make them pass vacuously.
    """
    tiers = repo.policy.get("tier", {})
    errors = []
    for name, tier in sorted(tiers.items()):
        for dep in tier.get("deps", []):
            if dep not in tiers:
                errors.append(f"tier.{name}: dependency {dep} is not a listed tier")
    for name, crate in sorted(repo.crates.items()):
        tier = crate.get("tier")
        if tier not in tiers:
            errors.append(f"crate.{name}: tier {tier!r} is not a listed tier")
            continue
        if tiers[tier].get("reserved"):
            errors.append(f"crate.{name}: tier {tier} is reserved; "
                          "no crate may be in it")
        if tier == "game":
            if not crate.get("game"):
                errors.append(f"crate.{name}: a game-tier crate names its game")
            if crate.get("side") not in GAME_SIDES:
                errors.append(f"crate.{name}: side {crate.get('side')!r} is "
                              f"not one of {', '.join(GAME_SIDES)}")
        else:
            for key in ("game", "side"):
                if key in crate:
                    errors.append(f"crate.{name}: {key} is for game-tier crates only")
    counts = {t: sum(c.get("tier") == t for c in repo.crates.values()) for t in tiers}
    return errors, ", ".join(f"{t} {n}" for t, n in counts.items())


def tier_edges(repo: Repo) -> list[tuple[str, str, str]]:
    """(crate, dependency, how) for every edge between listed crates.

    An edge is a local Cargo dependency of any kind (normal, build,
    dev, target-specific, renamed or not; a crate cannot name a crate
    it does not depend on), and also every entry of a crate's own
    deps list in rust/guardrails.toml, so that a grant the tier rules
    forbid fails before any manifest uses it. Edges to an unlisted
    crate are check_dependency_direction's to report.
    """
    found: dict[tuple[str, str], set[str]] = {}
    for crate_dir, pkg in repo.packages().items():
        name = repo.by_path.get(crate_dir)
        if name is None:
            continue
        for dep in pkg["dependencies"]:
            if dep["source"] is not None:
                continue
            target = repo.by_path.get(repo.rel(dep["path"]))
            if target is not None:
                found.setdefault((name, target), set()).add(dep["kind"] or "normal")
    for name, crate in repo.crates.items():
        for dep in crate.get("deps", []) + crate.get("dev_deps", []):
            if dep in repo.crates:
                found.setdefault((name, dep), set())
    return [(a, b, f"{', '.join(sorted(kinds))} dependency" if kinds
             else "granted by its deps list")
            for (a, b), kinds in sorted(found.items())]


def check_tier_direction(repo: Repo):
    """Every edge between listed crates stays inside its tier's deps.

    From the [tier.*] tables: contracts depends only on contracts;
    foundation depends on no local crate, and contracts may not name
    it; core cannot depend on legacy, sdk or game; sdk cannot depend
    on game or legacy. check_dependency_direction stays the
    per-crate rule; this one bounds what any per-crate deps list may
    grant, so a deps list that names a forbidden tier fails too.
    """
    tiers = repo.policy.get("tier", {})
    errors, edges = [], tier_edges(repo)
    for src, dst, how in edges:
        st, dt = repo.crates[src].get("tier"), repo.crates[dst].get("tier")
        if st not in tiers or dt not in tiers:
            continue  # check_tier_policy reports it
        if dt not in tiers[st].get("deps", []):
            errors.append(f"{src} ({st}) -> {dst} ({dt}), {how}: "
                          f"{st} may not depend on {dt}")
    return errors, f"{len(edges)} edges"


def game_crates(repo: Repo) -> dict[str, dict]:
    return {n: c for n, c in repo.crates.items() if c.get("tier") == "game"}


def check_game_isolation(repo: Repo):
    """A game crate names no other game's crates.

    Direct edges suffice: game crates may depend only on contracts,
    sdk and game crates (tier direction), and neither contracts nor
    sdk may depend on game, so any path from one game to another
    has a direct game-to-game edge on it.
    """
    games = game_crates(repo)
    errors = []
    for src, dst, how in tier_edges(repo):
        if src in games and dst in games and games[src].get("game") != games[dst].get("game"):
            errors.append(f"{src} (game {games[src].get('game')}) -> {dst} "
                          f"(game {games[dst].get('game')}), {how}: a game "
                          "crate cannot name another game's crates")
    return errors, f"{len(games)} game crates, " \
                   f"{len({c.get('game') for c in games.values()})} games"


def check_game_sides(repo: Repo):
    """A game's server side does not name its own client side.

    Through any chain of its own game's crates, too: a server crate
    that depends on a shared crate that depends on the client side
    links the client side all the same. Shared crates may be named
    by both sides.
    """
    games = game_crates(repo)
    edges: dict[str, list[tuple[str, str]]] = {}
    for src, dst, how in tier_edges(repo):
        if src in games and dst in games and games[src].get("game") == games[dst].get("game"):
            edges.setdefault(src, []).append((dst, how))
    errors = []
    for server in sorted(n for n, c in games.items() if c.get("side") == "server"):
        paths, stack = {server: [server]}, [server]
        while stack:
            here = stack.pop()
            for dst, how in edges.get(here, []):
                if dst in paths:
                    continue
                paths[dst] = paths[here] + [dst]
                if games[dst].get("side") == "client":
                    chain = " -> ".join(paths[dst])
                    errors.append(f"{chain} ({how}): game "
                                  f"{games[server].get('game')}'s server side "
                                  "cannot name its client side")
                else:
                    stack.append(dst)
    return errors, f"{sum(c.get('side') == 'server' for c in games.values())} server crates"


def check_deterministic_tiers(repo: Repo):
    """Crates in a deterministic tier (contracts, foundation, sdk,
    game) are no_std plus alloc, forbid(unsafe_code), have no statics
    at all, and resolve no [dependencies] nondeterministic crate.

    Stricter than the engine-wide checks: the policy flags std and
    unsafe may not exempt these crates, an immutable static is
    rejected too, not only interior-mutable ones, and the whole
    resolved graph counts, build and dev dependencies included,
    local packages as well as third-party ones.
    """
    tiers = repo.policy.get("tier", {})
    deterministic = {n for n, c in repo.crates.items()
                     if tiers.get(c.get("tier"), {}).get("deterministic")}
    patterns = [p.replace("_", "-") for p in
                repo.policy.get("dependencies", {}).get("nondeterministic", [])]
    errors = []
    for name in sorted(deterministic):
        for flag in ("std", "unsafe"):
            if repo.crates[name].get(flag):
                errors.append(f"{name}: {flag} = true, but tier "
                              f"{repo.crates[name]['tier']} is deterministic")
    checked = []
    for crate_dir, pkg in sorted(repo.packages().items()):
        name = repo.by_path.get(crate_dir)
        if name not in deterministic:
            continue
        checked.append(name)
        for root in repo.roots(pkg):
            attrs = crate_attributes(repo.tokens(root))
            if ["no_std"] not in attrs:
                errors.append(f"{root}: needs an unconditional #![no_std]")
            if not any(a[0] == "forbid" and "unsafe_code" in a for a in attrs if a):
                errors.append(f"{root}: needs an unconditional #![forbid(unsafe_code)]")
        for file in repo.crate_files(crate_dir):
            toks = repo.tokens(file)
            for i, tok in enumerate(toks):
                if is_word(tok, "static"):
                    errors.append(f"{file}:{tok[2]}: static in a deterministic tier")
                elif (is_word(tok, "extern") and i + 2 < len(toks)
                        and is_word(toks[i + 1], "crate")
                        and toks[i + 2][1] not in ("alloc", "core")):
                    errors.append(f"{file}:{tok[2]}: extern crate {toks[i + 2][1]}; "
                                  "a deterministic tier has core and alloc only")
        for dep, kinds in repo.resolved(pkg):
            hit = next((p for p in patterns if fnmatch.fnmatchcase(
                dep["name"].lower().replace("_", "-"), p)), None)
            if hit:
                errors.append(f"{name}: resolves {dep['name']} {dep['version']} "
                              f"({', '.join(kinds) or 'transitive'}), nondeterministic "
                              f"by {hit!r} in rust/guardrails.toml")
    return errors, f"{', '.join(checked) or 'no crates'}"


# ----------------------------------------------------------- artifact checks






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



def check_size(repo: Repo, wasm: Path, mode: str = "product"):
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
    gl_target = {name.split(".", 1)[1] for name in allowed
                 if name.startswith("gl.")}
    gl_actual = set()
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
            if module == "gl":
                gl_actual.add(field)
    # The gl group is exact, not subset: every declared GL entry
    # point is imported and none is invented. Non-gl groups stay
    # subset (declared contract not yet imported).
    errors += [f"gl.{name} is in the target allowlist but not imported"
               for name in sorted(gl_target - gl_actual)]
    return errors, (f"{len(actual)} imports, gl exact "
                    f"({len(gl_actual)}/{len(gl_target)}), subset of "
                    f"{len(allowed)} target")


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


HARNESS_MARKERS = (b"HARNESS_MATCH_DONE", b"HARNESS_TRANSCRIPT_DONE",
                   b"HARNESS_SCENE", b"harness_vclock", b"harness_net",
                   b"harness_seed", b"idt3_probe")


def check_product_harness_absent(repo: Repo, wasm: Path):
    """The product module carries no harness instrumentation.

    The markers are strings only harness code holds: ledger DONE
    lines, the scene print, and the harness settings it reads.
    tools/build.sh --debug builds the positive control.
    """
    data = wasm.read_bytes()
    errors = [f"harness marker {marker.decode()!r} is in {wasm.name}; "
              "the product build must not carry the harness"
              for marker in HARNESS_MARKERS if marker in data]
    return errors, "no harness markers"


# Product page hooks: URL-driven startup commands, the harness boot
# gate, and the test global. The debug page (web/raw-debug.html)
# carries them; the product page must not.
PAGE_HOOKS = (("URLSearchParams", "reads URL parameters"),
              ("location.search", "reads URL parameters"),
              ("__rawHost", "exposes the test global"),
              ("__rageShake", "exposes debug capture global"),
              ("jank.js", "imports debug jank monitor"),
              ("capture.js", "imports debug capture bundle"),
              ("queueCommand", "queues console commands"),
              ("harness", "names the harness"))


PAGE_COMPANIONS = ("engine-worker.js", "engine-worker-core.js", "engine-client.js")
FORBIDDEN_PRODUCT_FILES = ("jank.js", "capture.js")


def check_product_page(repo: Repo, page: Path):
    """The product page takes no URL parameters and exposes no test hooks."""
    if not page.is_file():
        return [f"{page} missing (build first)"], ""
    # The page, and the worker and client scripts beside it: the
    # engine runs in the worker, so a hook there is a hook in the
    # product. The debug build installs its own worker under the
    # product worker's name and fails here the same way.
    errors = []
    for name in FORBIDDEN_PRODUCT_FILES:
        if (page.parent / name).is_file():
            errors.append(
                f"{name} is in {page.parent.name}/; jank and capture tracking belong only in dist-debug/")
    for name in (page.name, *PAGE_COMPANIONS):
        path = page.parent / name
        if not path.is_file():
            continue
        text = path.read_text()
        errors += [f"{name} {why} ({needle!r})"
                   for needle, why in PAGE_HOOKS if needle in text]
    return errors, "no test hooks"


def check_product_retired(repo: Repo, map_path: Path):
    """No C is linked into the shipped raw product.

    The product linker map (tools/build.sh writes
    build/host_web.map) names every linked object. Every object
    must be a Rust codegen unit or the linker internal object.
    That is stronger than a retired-source list: any C object,
    retired or not, fails.
    """
    product = read_link_map(map_path)
    errors = []
    objects = {o for objs in product.values() for o in objs}
    for o in sorted(objects):
        inner = o.rsplit("(", 1)[-1].rstrip(")")
        if o != "<internal>" and not inner.endswith(".rcgu.o"):
            errors.append(f"non-Rust object linked into the product: {o}")
    return errors, f"{len(objects)} objects, all Rust"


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
    ap.add_argument("mode", choices=("source", "product"))
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parent.parent)
    ap.add_argument("--wasm", type=Path,
                    help="product: default dist/host_web.wasm")
    ap.add_argument("--map", type=Path,
                    help="product: default build/host_web.map")
    args = ap.parse_args(argv)
    repo = Repo(args.root)
    root = repo.root
    if args.mode == "source":
        return run([
            ("policy paths exist", check_policy_paths, repo),
            ("dependency direction", check_dependency_direction, repo),
            ("systems are no_std", check_no_std, repo),
            ("unsafe code forbidden", check_forbid_unsafe, repo),
            ("no globals", check_no_globals, repo),
            ("FFI stays in place", check_ffi_in_place, repo),
            ("dependencies approved", check_dependencies_approved, repo),
            ("no banned crates", check_no_banned_crates, repo),
            ("checks have teeth", check_checks_have_teeth, repo),
            ("target host imports", check_target_imports, repo),
            ("test features default off", check_test_features_default_off, repo),
            ("tier policy", check_tier_policy, repo),
            ("tier direction", check_tier_direction, repo),
            ("game isolation", check_game_isolation, repo),
            ("game sides", check_game_sides, repo),
            ("deterministic tiers", check_deterministic_tiers, repo),
        ])
    wasm = args.wasm or root / "dist/host_web.wasm"
    return run([
        ("size report", check_size, repo, wasm, "product"),
        ("product imports", check_product_imports, repo, wasm),
        ("product cbot absent", check_product_cbot_absent, repo, wasm),
        ("product harness absent", check_product_harness_absent, repo, wasm),
        ("product page", check_product_page, repo,
         wasm.parent / "raw.html"),
        ("product C absent", check_product_retired, repo,
         args.map or root / "build/host_web.map"),
    ])

if __name__ == "__main__":
    sys.exit(main())
