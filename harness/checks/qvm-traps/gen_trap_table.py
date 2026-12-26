#!/usr/bin/env python3
"""Generate trap artifacts from trap_signatures.json (schema 2).

Single source of truth: harness/checks/qvm-traps/trap_signatures.json.
Generated outputs:
  engine/code/qcommon/vm_trap_table.h   host trap signature table
  generated/{game,cgame,ui}_syscalls.asm        guest equ tables
  generated/{game,cgame,ui}_trap_prototypes.h   C guest prototypes
  generated/{game,cgame,ui}_traps.rs            Rust guest bindings
  generated/shared_types.rs                     Rust shared struct types
  generated/shared_types.h                      C shared struct types
  generated/shared_types_assert.c               layout proof vs C headers

The shared types are registered in the JSON shared_types section and
harvested mechanically from the C header named per type, which stays
the one definition; the registry pins the size and key offsets the
harvest must reproduce.

Also verifies that every trap matches the C enum values in
g_public.h / cg_public.h / ui_public.h / qcommon.h, the active switch
cases in sv_game.c / cl_cgame.c / cl_ui.c, the hand-maintained guest
asm equ tables entry for entry, the C prototypes in the module local
headers, and the Rust host dispatch trap numbers. Known divergences
are ledgered in the JSON (known_divergences), never silently fixed.

Usage:
  python3 harness/checks/qvm-traps/gen_trap_table.py          # write outputs
  python3 harness/checks/qvm-traps/gen_trap_table.py --check  # verify only
"""
import argparse
import ast
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
TABLE_JSON = HERE / "trap_signatures.json"
OUT_HEADER = ROOT / "engine" / "code" / "qcommon" / "vm_trap_table.h"

VALID_ARG_KINDS = ("i32", "f32", "string", "in_buf", "out_buf")
VALID_RET_KINDS = ("void", "i32", "f32")

ARG_KIND_ENUM = {
    "i32": "VM_ARG_I32",
    "f32": "VM_ARG_F32",
    "string": "VM_ARG_STRING",
    "in_buf": "VM_ARG_IN_BUF",
    "out_buf": "VM_ARG_OUT_BUF",
}

EXCEPTION_FLAGS = {
    "shared_memory_registration": "VM_TRAP_EXC_LOCATE_GAME_DATA",
    "entity_linking": "VM_TRAP_EXC_ENTITY_LINK",
    "entity_portal": "VM_TRAP_EXC_ENTITY_PORTAL",
    "reentrant_vm_call": "VM_TRAP_EXC_REENTRANT",
    "reentrant_console": "VM_TRAP_EXC_REENTRANT",
    "reentrant_console_and_arg_rewrite": "VM_TRAP_EXC_REENTRANT | VM_TRAP_EXC_UI_CMD_REWRITE",
    "non_returning_longjmp": "VM_TRAP_EXC_NORETURN",
    "unbounded_cstr_output": "VM_TRAP_EXC_CSTR_OUT",
    "inplace_cstr_mutation": "VM_TRAP_EXC_CSTR_INOUT",
    "fixed_17_byte_write": "VM_TRAP_EXC_UI_CDKEY",
    "bot_client_alloc_entity_write": "VM_TRAP_EXC_BOT_ALLOC",
    "bot_client_free_entity_write": "VM_TRAP_EXC_BOT_FREE",
}


def parse_c_enum(text: str, enum_name: str) -> dict[str, int]:
    m = re.search(
        r"typedef\s+enum\s*\{([^}]*)\}\s*" + re.escape(enum_name) + r"\s*;",
        text,
        re.S,
    )
    if not m:
        raise RuntimeError(f"enum {enum_name} not found")
    body = re.sub(r"//.*", "", m.group(1))
    body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
    val = 0
    out: dict[str, int] = {}
    for item in body.split(","):
        item = item.strip()
        if not item:
            continue
        if "=" in item:
            k, v = [x.strip() for x in item.split("=", 1)]
            val = int(v, 0)
        else:
            k = item
        out[k] = val
        val += 1
    return out


def parse_switch_cases(text: str, fn_sig: str) -> list[str]:
    idx = text.index(fn_sig)
    body = text[idx:]
    end = body.index("default:")
    body = body[: end + len("default:")]
    # Strip block and line comments before matching case labels.
    body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
    body = re.sub(r"//.*", "", body)
    return re.findall(r"\bcase\s+([A-Z0-9_]+)\s*:", body)


def validate_against_engine(table: dict) -> list[str]:
    errors: list[str] = []
    qcommon_h = (ROOT / "engine/code/qcommon/qcommon.h").read_text()
    g_h = (ROOT / "engine/code/game/g_public.h").read_text()
    cg_h = (ROOT / "engine/code/cgame/cg_public.h").read_text()
    ui_h = (ROOT / "engine/code/ui/ui_public.h").read_text()

    shared = parse_c_enum(qcommon_h, "sharedTraps_t")
    enums = {
        "game": {**parse_c_enum(g_h, "gameImport_t"), **shared},
        "cgame": parse_c_enum(cg_h, "cgameImport_t"),
        "ui": parse_c_enum(ui_h, "uiImport_t"),
    }
    exports_enums = {
        "game": parse_c_enum(g_h, "gameExport_t"),
        "cgame": parse_c_enum(cg_h, "cgameExport_t"),
        "ui": parse_c_enum(ui_h, "uiExport_t"),
    }
    switches = {
        "game": parse_switch_cases(
            (ROOT / "engine/code/server/sv_game.c").read_text(),
            "intptr_t SV_GameSystemCalls",
        ),
        "cgame": parse_switch_cases(
            (ROOT / "engine/code/client/cl_cgame.c").read_text(),
            "intptr_t CL_CgameSystemCalls",
        ),
        "ui": parse_switch_cases(
            (ROOT / "engine/code/client/cl_ui.c").read_text(),
            "intptr_t CL_UISystemCalls",
        ),
    }

    for mod_name in ("game", "cgame", "ui"):
        mod = table["modules"].get(mod_name)
        if not mod:
            errors.append(f"missing module {mod_name}")
            continue

        # Exports check
        exp_enum = exports_enums[mod_name]
        seen_exp = set()
        for exp in mod["exports"]:
            ename = exp["name"]
            eid = exp["id"]
            if ename not in exp_enum:
                errors.append(f"{mod_name}: unknown export {ename}")
            elif exp_enum[ename] != eid:
                errors.append(
                    f"{mod_name}: export {ename} id {eid} != C {exp_enum[ename]}"
                )
            seen_exp.add(ename)
        for ename in exp_enum:
            if ename not in seen_exp:
                errors.append(f"{mod_name}: missing export {ename}")

        # Traps check
        c_enum = enums[mod_name]
        c_cases = set(switches[mod_name])
        seen_ids: set[int] = set()
        seen_names: set[str] = set()
        for t in mod["traps"]:
            tid = t["id"]
            tname = t["name"]
            if tid in seen_ids:
                errors.append(f"{mod_name}: duplicate trap id {tid}")
            seen_ids.add(tid)
            seen_names.add(tname)

            if tname not in c_enum:
                errors.append(f"{mod_name}: trap {tname} not in C enum")
            elif c_enum[tname] != tid:
                errors.append(
                    f"{mod_name}: trap {tname} id {tid} != C enum {c_enum[tname]}"
                )
            if tname not in c_cases:
                errors.append(f"{mod_name}: trap {tname} not handled in C switch")

            if t["ret"] not in VALID_RET_KINDS:
                errors.append(f"{mod_name}.{tname}: bad ret kind {t['ret']}")

            if "exception" in t:
                ek = t["exception"].get("kind")
                if ek not in EXCEPTION_FLAGS:
                    errors.append(f"{mod_name}.{tname}: unknown exception kind {ek}")

            nargs = len(t["args"])
            if nargs > 14:
                errors.append(f"{mod_name}.{tname}: too many args ({nargs})")
            for idx, arg in enumerate(t["args"], 1):
                kind = arg["kind"]
                if kind not in VALID_ARG_KINDS:
                    errors.append(
                        f"{mod_name}.{tname} arg {idx}: bad kind {kind}"
                    )
                if kind in ("in_buf", "out_buf"):
                    sz = arg.get("size")
                    if not isinstance(sz, dict) or len(sz) != 1:
                        errors.append(
                            f"{mod_name}.{tname} arg {idx}: buffer missing size spec"
                        )
                    else:
                        sk, sv = next(iter(sz.items()))
                        if sk == "arg":
                            if not (1 <= sv <= nargs):
                                errors.append(
                                    f"{mod_name}.{tname} arg {idx}: size arg {sv} out of range"
                                )
                        elif sk == "arg_elem":
                            if not (1 <= sv[0] <= nargs):
                                errors.append(
                                    f"{mod_name}.{tname} arg {idx}: size arg_elem {sv} out of range"
                                )
                        elif sk == "arg_mul_elem":
                            if not (1 <= sv[0] <= nargs and 1 <= sv[1] <= nargs):
                                errors.append(
                                    f"{mod_name}.{tname} arg {idx}: size arg_mul_elem {sv} out of range"
                                )
                        elif sk not in ("const", "cstr_max", "fixed_bytes"):
                            errors.append(
                                f"{mod_name}.{tname} arg {idx}: bad size kind {sk}"
                            )

        missing = sorted(c_cases - seen_names)
        if missing:
            errors.append(f"{mod_name}: C switch cases missing from table: {missing}")

    return errors


def _format_write_spec(arg_idx: int, arg: dict) -> str:
    sz = arg["size"]
    sk, sv = next(iter(sz.items()))
    nullable = 1 if arg.get("nullable") else 0
    if sk == "const":
        return f"{{ {arg_idx}, VM_WSIZE_CONST, 0, (int)({sv}), {nullable} }}"
    if sk == "arg":
        return f"{{ {arg_idx}, VM_WSIZE_ARG, {sv}, 1, {nullable} }}"
    if sk == "arg_elem":
        return f"{{ {arg_idx}, VM_WSIZE_ARG_ELEM, {sv[0]}, (int)({sv[1]}), {nullable} }}"
    if sk == "cstr_max":
        return f"{{ {arg_idx}, VM_WSIZE_CSTR, 0, (int)({sv}), {nullable} }}"
    if sk == "fixed_bytes":
        return f"{{ {arg_idx}, VM_WSIZE_CONST, 0, {int(sv)}, {nullable} }}"
    raise ValueError(f"unsupported out_buf size kind: {sk}")


def generate_header(table: dict) -> str:
    lines: list[str] = []
    lines.append("/*")
    lines.append(" * idtech3-wasm: AUTO-GENERATED FILE — DO NOT EDIT BY HAND.")
    lines.append(" * Source of truth: harness/checks/qvm-traps/trap_signatures.json")
    lines.append(" * Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py")
    lines.append(" */")
    lines.append("#ifndef VM_TRAP_TABLE_H")
    lines.append("#define VM_TRAP_TABLE_H")
    lines.append("")
    lines.append("typedef enum {")
    lines.append("\tVM_ARG_I32 = 0,")
    lines.append("\tVM_ARG_F32 = 1,")
    lines.append("\tVM_ARG_STRING = 2,")
    lines.append("\tVM_ARG_IN_BUF = 3,")
    lines.append("\tVM_ARG_OUT_BUF = 4")
    lines.append("} vmTrapArgKind_t;")
    lines.append("")
    lines.append("typedef enum {")
    lines.append("\tVM_WSIZE_NONE = 0,")
    lines.append("\tVM_WSIZE_CONST = 1,")
    lines.append("\tVM_WSIZE_ARG = 2,")
    lines.append("\tVM_WSIZE_ARG_ELEM = 3,")
    lines.append("\tVM_WSIZE_CSTR = 4")
    lines.append("} vmTrapWriteSizeKind_t;")
    lines.append("")
    lines.append("#define VM_TRAP_EXC_NONE            0x0000")
    lines.append("#define VM_TRAP_EXC_LOCATE_GAME_DATA 0x0001")
    lines.append("#define VM_TRAP_EXC_ENTITY_LINK     0x0002")
    lines.append("#define VM_TRAP_EXC_ENTITY_PORTAL   0x0004")
    lines.append("#define VM_TRAP_EXC_REENTRANT       0x0008")
    lines.append("#define VM_TRAP_EXC_NORETURN        0x0010")
    lines.append("#define VM_TRAP_EXC_CSTR_OUT        0x0020")
    lines.append("#define VM_TRAP_EXC_CSTR_INOUT      0x0040")
    lines.append("#define VM_TRAP_EXC_UI_CDKEY        0x0080")
    lines.append("#define VM_TRAP_EXC_UI_CMD_REWRITE  0x0100")
    lines.append("#define VM_TRAP_EXC_BOT_ALLOC       0x0200")
    lines.append("#define VM_TRAP_EXC_BOT_FREE        0x0400")
    lines.append("")
    lines.append("#define VM_TRAP_MAX_ARGS   14")
    lines.append("#define VM_TRAP_MAX_WRITES  4")
    lines.append("")
    lines.append("typedef struct {")
    lines.append("\tunsigned char argIndex;  /* 1-based index into syscall args[] */")
    lines.append("\tunsigned char sizeKind;  /* vmTrapWriteSizeKind_t */")
    lines.append("\tunsigned char sizeArg;   /* 1-based length arg index, or 0 */")
    lines.append("\tint           elemBytes; /* const bytes, elem size, or cstr max */")
    lines.append("\tunsigned char nullable;")
    lines.append("} vmTrapWriteSpec_t;")
    lines.append("")
    lines.append("typedef struct {")
    lines.append("\tint               id;")
    lines.append("\tconst char       *name;")
    lines.append("\tunsigned char     nargs;")
    lines.append("\tunsigned char     argKinds[VM_TRAP_MAX_ARGS];")
    lines.append("\tunsigned char     nwrites;")
    lines.append("\tvmTrapWriteSpec_t writes[VM_TRAP_MAX_WRITES];")
    lines.append("\tunsigned short    excFlags;")
    lines.append("} vmTrapSig_t;")
    lines.append("")
    lines.append("typedef struct {")
    lines.append("\tint           id;")
    lines.append("\tconst char   *name;")
    lines.append("\tunsigned char nargs;")
    lines.append("} vmExportSig_t;")
    lines.append("")

    for mod_name in ("game", "cgame", "ui"):
        mod = table["modules"][mod_name]
        lines.append(f"static const vmExportSig_t vmExports_{mod_name}[] = {{")
        for exp in mod["exports"]:
            lines.append(
                f'\t{{ {exp["id"]:2d}, "{exp["name"]}", {len(exp["args"])} }},'
            )
        lines.append("};")
        lines.append("")

        lines.append(f"static const vmTrapSig_t vmTraps_{mod_name}[] = {{")
        for t in mod["traps"]:
            akinds = [ARG_KIND_ENUM[arg["kind"]] for arg in t["args"]]
            akinds_str = ", ".join(akinds) if akinds else "0"
            writes = [
                _format_write_spec(idx, arg)
                for idx, arg in enumerate(t["args"], 1)
                if arg["kind"] == "out_buf"
            ]
            if len(writes) > 4:
                raise ValueError(f"{t['name']} has >4 out_buf args")
            writes_str = ", ".join(writes) if writes else "{ 0, 0, 0, 0, 0 }"
            eflags = (
                EXCEPTION_FLAGS[t["exception"]["kind"]]
                if "exception" in t
                else "VM_TRAP_EXC_NONE"
            )
            lines.append(
                f'\t{{ {t["id"]:3d}, "{t["name"]}", {len(t["args"]):2d}, '
                f"{{ {akinds_str} }}, {len(writes)}, {{ {writes_str} }}, {eflags} }},"
            )
        lines.append("};")
        lines.append("")

    lines.append("#endif /* VM_TRAP_TABLE_H */")
    lines.append("")
    return "\n".join(lines)


# --- Schema 2: guest bindings generation and parity validation ---

GENERATED_DIR = HERE / "generated"

MODULE_FILES = {
    "game": {
        "asm": "engine/code/game/g_syscalls.asm",
        "headers": ["engine/code/game/g_local.h"],
    },
    "cgame": {
        "asm": "engine/code/cgame/cg_syscalls.asm",
        "headers": ["engine/code/cgame/cg_local.h"],
    },
    "ui": {
        "asm": "engine/code/ui/ui_syscalls.asm",
        "headers": ["engine/code/ui/ui_local.h", "engine/code/ui/ui_shared.h"],
    },
}

# Symbols whose c_ret/c_params do not come from a module local header
# prototype (shared math/memory, capsule, PC traps). Ledger:
# known_divergences/missing-header-prototypes.
_SHARED_NO_PROTO = {
    "memset", "memcpy", "strncpy", "sin", "cos", "atan2", "sqrt",
    "floor", "ceil", "acos",
}
NO_HEADER_PROTO = {
    "game": _SHARED_NO_PROTO | {
        "MatrixMultiply", "AngleVectors", "PerpendicularVector",
        "trap_TraceCapsule", "trap_EntityContactCapsule",
        "trap_BotLibLoadSource", "trap_BotLibFreeSource",
        "trap_BotLibReadToken", "trap_BotLibSourceFileAndLine",
    },
    "cgame": _SHARED_NO_PROTO | {
        "trap_CM_TempCapsuleModel", "trap_PC_AddGlobalDefine",
        "trap_PC_LoadSource", "trap_PC_FreeSource",
        "trap_PC_ReadToken", "trap_PC_SourceFileAndLine",
    },
    # ui PC prototypes live in ui_shared.h and are header-validated.
    "ui": _SHARED_NO_PROTO,
}

# Header prototypes with no trap number. Ledger:
# known_divergences/extra-header-prototypes.
EXTRA_HEADER_PROTOS = {
    "game": {"trap_Args", "trap_Cvar_VariableValue"},
    "cgame": {"trap_loadCamera", "trap_startCamera", "trap_getCameraInfo"},
    "ui": set(),
}

# Generated asm entries the hand tables lack. Ledger:
# known_divergences/game-matrix-angle-asm.
ASM_GENERATED_ONLY = {
    "game": {"MatrixMultiply": -108, "AngleVectors": -109,
             "PerpendicularVector": -110},
    "cgame": {},
    "ui": {},
}

# Rust dispatch names with no table trap. Ledger:
# known_divergences/cgame-testprint.
RUST_DISPATCH_EXTRA = {
    "game": {},
    "cgame": {109: "CG_TESTPRINTINT", 110: "CG_TESTPRINTFLOAT"},
}

# c_ret values whose implied kind differs from the table ret kind.
# Ledger: memset-memcpy-ret, pc-free-source-ret, ui-lerptag-ret.
RET_KIND_EXCEPTIONS = {
    ("game", "TRAP_MEMSET"), ("game", "TRAP_MEMCPY"),
    ("cgame", "CG_MEMSET"), ("cgame", "CG_MEMCPY"),
    ("cgame", "CG_PC_FREE_SOURCE"),
    ("ui", "UI_MEMSET"), ("ui", "UI_MEMCPY"), ("ui", "UI_CM_LERPTAG"),
}

# C type -> Rust guest binding type. Every word crossing the trap
# boundary is 32 bits in QVM (q3lcc long is 4 bytes), so long maps to
# i32. Struct pointers map to opaque aliases generated beside the
# bindings; the guest crate replaces the aliases with repr(C) types.
RUST_TYPE_MAP = {
    "void": "()",
    "int": "i32",
    "long": "i32",
    "unsigned long int": "u32",
    "float": "f32",
    "qboolean": "i32",
    "fsMode_t": "i32",
    "fileHandle_t": "i32",
    "clipHandle_t": "i32",
    "qhandle_t": "i32",
    "sfxHandle_t": "i32",
    "e_status": "i32",
    "char *": "*mut core::ffi::c_char",
    "const char *": "*const core::ffi::c_char",
    "void *": "*mut core::ffi::c_void",
    "const void *": "*const core::ffi::c_void",
    "int *": "*mut i32",
    "float *": "*mut f32",
    "const float *": "*const f32",
    "fileHandle_t *": "*mut i32",
    "vec3_t": "*mut f32",
    "const vec3_t": "*const f32",
    "vec3_t *": "*mut [f32; 3]",
    "const vec3_t *": "*const [f32; 3]",
    "vec3_t [3]": "*mut [f32; 3]",
    "float [3][3]": "*mut [f32; 9]",
}

RUST_KEYWORDS = {
    "type", "ref", "match", "move", "loop", "box", "where", "fn",
    "let", "mut", "in", "self", "Self", "super", "crate", "async",
    "await", "dyn", "abstract", "become", "do", "final", "macro",
    "override", "priv", "typeof", "unsized", "virtual", "yield",
    "try", "static", "const", "enum", "struct", "trait", "impl",
    "mod", "pub", "use", "as", "extern", "unsafe", "where",
    "for", "while", "return", "break", "continue", "if", "else",
}


def rust_type(c_type: str) -> str:
    if c_type in RUST_TYPE_MAP:
        return RUST_TYPE_MAP[c_type]
    m = re.fullmatch(r"(const )?([A-Za-z_]\w*_t) \*", c_type)
    if m:
        return f"{'*const' if m.group(1) else '*mut'} {rust_alias(m.group(2))}"
    raise ValueError(f"no Rust mapping for C type {c_type!r}")


def rust_alias(c_name: str) -> str:
    parts = c_name[:-2].split("_")
    return "".join(part[:1].upper() + part[1:] for part in parts)


def rust_param_name(name: str) -> str:
    name = re.sub(r"[^A-Za-z0-9_]", "_", name)
    if name in RUST_KEYWORDS or name[:1].isdigit():
        name += "_"
    return name


def parse_asm_equ(text: str) -> dict[str, int]:
    out = {}
    for line in text.splitlines():
        m = re.match(r"\s*equ\s+(\S+)\s+(-?\d+)", line)
        if m:
            out[m.group(1)] = int(m.group(2))
    return out


def _split_params(params: str) -> list[str]:
    if params in ("", "void"):
        return []
    out, depth, cur = [], 0, ""
    for ch in params:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            out.append(cur.strip())
            cur = ""
        else:
            cur += ch
    if cur.strip():
        out.append(cur.strip())
    return out


def _param_type(p: str) -> str:
    p = " ".join(re.sub(r"/\*.*?\*/", "", p).split()).replace("char*", "char *")
    m = re.match(r"^(.*?)([A-Za-z_]\w*)(\s*(\[[^\]]*\])+)$", p)
    if m and m.group(1).strip():
        return f"{m.group(1).strip()} {m.group(3).strip()}"
    if "(" in p:
        return p
    parts = p.rsplit(None, 1)
    if (len(parts) == 2 and re.fullmatch(r"\*?[A-Za-z_]\w*", parts[1])
            and parts[0] not in ("unsigned", "const")):
        ty = parts[0] + (" *" if parts[1].startswith("*") else "")
        return ty.strip()
    return p


def parse_c_prototypes(text: str) -> dict[str, tuple[str, list[str]]]:
    text = re.sub(r"//.*", "", text)
    out = {}
    for m in re.finditer(
            r"(?m)^[ \t]*([A-Za-z_][\w ]*?\*?)[ \t]+(trap_\w+)\s*"
            r"\(([^;{}]*?)\)\s*(?:Q_NO_RETURN\s*)?;", text, re.S):
        ret = " ".join(m.group(1).split()).replace("char*", "char *")
        params = [_param_type(p)
                  for p in _split_params(" ".join(m.group(3).split()))]
        out[m.group(2)] = (ret, params)
    return out


def validate_schema2(table: dict) -> list[str]:
    errors = []
    if table.get("schema_version") != 2:
        errors.append(f"schema_version {table.get('schema_version')} != 2")
    for mod_name, mod in table["modules"].items():
        symbols = set()
        for t in mod["traps"]:
            for field in ("symbol", "c_ret", "c_params"):
                if field not in t:
                    errors.append(f"{mod_name}.{t['name']}: missing {field}")
            if "symbol" in t:
                if t["symbol"] in symbols:
                    errors.append(f"{mod_name}: duplicate symbol {t['symbol']}")
                symbols.add(t["symbol"])
            if "c_params" in t and len(t["c_params"]) != len(t["args"]):
                errors.append(
                    f"{mod_name}.{t['name']}: c_params {len(t['c_params'])}"
                    f" != args {len(t['args'])}")
            if "c_ret" in t:
                implied = {"void": "void", "float": "f32"}.get(t["c_ret"], "i32")
                if implied != t["ret"] and (mod_name, t["name"]) not in RET_KIND_EXCEPTIONS:
                    errors.append(
                        f"{mod_name}.{t['name']}: c_ret {t['c_ret']} implies"
                        f" {implied}, table ret {t['ret']}")
            for c_type in [t.get("c_ret", "")] + t.get("c_params", []):
                try:
                    rust_type(c_type)
                except ValueError as e:
                    errors.append(f"{mod_name}.{t['name']}: {e}")
    return errors


def validate_asm_parity(table: dict) -> list[str]:
    errors = []
    for mod_name, files in MODULE_FILES.items():
        hand = parse_asm_equ((ROOT / files["asm"]).read_text())
        mod = table["modules"][mod_name]
        expected = {t["symbol"]: -(t["id"] + 1) for t in mod["traps"]}
        for extra in mod.get("extra_asm_symbols", []):
            expected[extra["symbol"]] = extra["value"]
        for sym, val in expected.items():
            if sym in ASM_GENERATED_ONLY[mod_name]:
                if sym in hand:
                    errors.append(
                        f"{mod_name}: {sym} now in hand asm; update ledger")
                continue
            if hand.get(sym) != val:
                errors.append(
                    f"{mod_name}: asm {sym} hand={hand.get(sym)} table={val}")
        for sym, val in hand.items():
            if expected.get(sym) != val:
                errors.append(
                    f"{mod_name}: hand asm {sym}={val} not in table"
                    f" (table={expected.get(sym)})")
    return errors


def validate_c_prototype_parity(table: dict) -> list[str]:
    errors = []
    for mod_name, files in MODULE_FILES.items():
        protos: dict[str, tuple[str, list[str]]] = {}
        for h in files["headers"]:
            protos.update(parse_c_prototypes((ROOT / h).read_text()))
        mod = table["modules"][mod_name]
        symbols = {t["symbol"] for t in mod["traps"]}
        for t in mod["traps"]:
            sym = t["symbol"]
            if sym in NO_HEADER_PROTO[mod_name]:
                if sym in protos:
                    errors.append(
                        f"{mod_name}: {sym} now has a header prototype;"
                        " update ledger")
                continue
            if sym not in protos:
                errors.append(f"{mod_name}: {sym} missing header prototype")
                continue
            ret, params = protos[sym]
            if ret != t["c_ret"] or params != t["c_params"]:
                errors.append(
                    f"{mod_name}.{t['name']}: header {ret} ({params})"
                    f" != table {t['c_ret']} ({t['c_params']})")
        for sym in protos:
            if sym not in symbols and sym not in EXTRA_HEADER_PROTOS[mod_name]:
                errors.append(
                    f"{mod_name}: header prototype {sym} not in table")
    return errors


def validate_rust_dispatch(table: dict) -> list[str]:
    errors = []
    game = {t["name"]: t["id"] for t in table["modules"]["game"]["traps"]}
    traps_rs = (ROOT / "rust/runtime/src/server_host/traps.rs").read_text()
    consts = {m.group(1): int(m.group(2)) for m in re.finditer(
        r"pub const ([A-Z0-9_]+): i32 = (-?\d+);", traps_rs)}
    for name, val in consts.items():
        if name in game and game[name] != val:
            errors.append(f"game dispatch const {name}={val} != table {game[name]}")
    cgame = {t["id"]: t["name"] for t in table["modules"]["cgame"]["traps"]}
    cgame_rs = (ROOT / "rust/runtime/src/client_host/cgame.rs").read_text()
    arms = {int(m.group(1)): m.group(2) for m in re.finditer(
        r'^\s+(\d+) => "([A-Z0-9_]+)",', cgame_rs, re.M)}
    if not arms:
        errors.append("cgame dispatch name table not found")
    for num, name in arms.items():
        if RUST_DISPATCH_EXTRA["cgame"].get(num) == name:
            continue
        if cgame.get(num) != name:
            errors.append(
                f"cgame dispatch {num} => {name} != table {cgame.get(num)}")
    for num, name in cgame.items():
        if arms.get(num) != name:
            errors.append(f"cgame table {num} {name} missing from dispatch names")
    return errors


def validate_all(table: dict) -> list[str]:
    return (validate_against_engine(table) + validate_schema2(table)
            + validate_asm_parity(table) + validate_c_prototype_parity(table)
            + validate_rust_dispatch(table) + validate_shared_types(table))


def _banner(kind: str) -> list[str]:
    return [
        f"Generated {kind}. Do not edit by hand.",
        "Source of truth: harness/checks/qvm-traps/trap_signatures.json",
        "Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py",
    ]


def generate_asm(table: dict, mod_name: str) -> str:
    mod = table["modules"][mod_name]
    # q3asm comments start with ; (// is an unknown token there).
    lines = [f"; {line}" for line in _banner(f"{mod_name} guest equ table")]
    lines += ["", "code", ""]
    for t in sorted(mod["traps"], key=lambda t: t["id"]):
        lines.append(f"equ\t{t['symbol']}\t{-(t['id'] + 1)}")
    extras = mod.get("extra_asm_symbols", [])
    if extras:
        lines += ["", "; Extra symbols preserved from the hand table;"
                  " see known_divergences in trap_signatures.json."]
        for extra in extras:
            lines.append(f"equ\t{extra['symbol']}\t{extra['value']}")
    lines.append("")
    return "\n".join(lines)


def _c_param(c_type: str, name: str) -> str:
    if "[" in c_type:
        base, _, rest = c_type.partition("[")
        return f"{base.strip()} {name}[{rest}"
    return f"{c_type} {name}"


def generate_c_prototypes(table: dict, mod_name: str) -> str:
    mod = table["modules"][mod_name]
    guard = f"VM_TRAP_PROTOTYPES_{mod_name.upper()}_H"
    lines = ["/*"] + [f" * {line}" for line in _banner(
        f"{mod_name} guest trap prototypes")] + [" */"]
    lines += [f"#ifndef {guard}", f"#define {guard}", "",
              "/* Include after the module local header: parameter types",
              " * (vec3_t, trace_t, ...) must already be declared. */", ""]
    for t in sorted(mod["traps"], key=lambda t: t["id"]):
        params = ", ".join(
            _c_param(c_type, arg["name"])
            for c_type, arg in zip(t["c_params"], t["args"])) or "void"
        lines.append(f"{t['c_ret']} {t['symbol']}({params});")
    lines += ["", f"#endif /* {guard} */", ""]
    return "\n".join(lines)


def generate_rust_bindings(table: dict, mod_name: str) -> str:
    mod = table["modules"][mod_name]
    aliases = set()
    for t in mod["traps"]:
        for c_type in [t["c_ret"]] + t["c_params"]:
            if c_type in RUST_TYPE_MAP:
                continue
            m = re.fullmatch(r"(?:const )?([A-Za-z_]\w*_t) \*", c_type)
            if m:
                aliases.add(rust_alias(m.group(1)))
    lines = [f"//! {line}" for line in _banner(f"{mod_name} guest trap bindings")]
    lines += [
        "//!",
        "//! Trap numbers are constants; the extern declarations are the",
        "//! guest symbols the translator resolves to negative trap",
        "//! addresses. Struct aliases are opaque placeholders: the guest",
        "//! crate replaces them with repr(C) types of the same names.",
        "",
        "#![allow(non_snake_case, non_camel_case_types, dead_code)]",
        "",
    ]
    for alias in sorted(aliases):
        lines.append(f"pub type {alias} = core::ffi::c_void;")
    if aliases:
        lines.append("")
    for t in sorted(mod["traps"], key=lambda t: t["id"]):
        lines.append(f"pub const {t['name']}: i32 = {t['id']};")
    lines += ["", 'extern "C" {']
    for t in sorted(mod["traps"], key=lambda t: t["id"]):
        params = ", ".join(
            f"{rust_param_name(arg['name'])}: {rust_type(c_type)}"
            for c_type, arg in zip(t["c_params"], t["args"]))
        ret = rust_type(t["c_ret"])
        ret = "" if ret == "()" else f" -> {ret}"
        lines.append(f"    pub fn {t['symbol']}({params}){ret};")
    lines += ["}", ""]
    return "\n".join(lines)


# --- Shared types: harvest, layout, generation (M4 lane A) ---
#
# The registry in trap_signatures.json (shared_types) names each type,
# the C header that defines it, its pinned size, and key field offsets.
# The field list itself is harvested from that header, so the header
# stays the one definition and there is no second field list to drift.
# Layout is computed under the 32-bit QVM ABI. Every type in the set
# is pointer-free with int/float/enum/handle fields, so the layout is
# also the host layout, which shared_types_assert.c proves against the
# real headers. A field type outside the leaf table below (a pointer,
# long, double, a bitfield, an unregistered struct) fails validation
# loudly instead of generating a layout that might diverge.

# Headers scanned for array-dimension constants, in include order:
# q_shared.h is included first by every module, so its definition of a
# name wins over a later header redefining it.
SHARED_DEFINE_HEADERS = (
    "engine/code/qcommon/q_shared.h",
    "engine/code/game/g_public.h",
    "engine/code/cgame/cg_public.h",
    "engine/code/renderercommon/tr_types.h",
)

# Leaf field type -> (Rust type, generated C type, size, alignment).
# Enum, handle, and qboolean fields are int in the generated C header
# and i32 in Rust; the original C type name is kept as a field comment.
SHARED_LEAF_TYPES = {
    "int": ("i32", "int", 4, 4),
    "float": ("f32", "float", 4, 4),
    "char": ("core::ffi::c_char", "char", 1, 1),
    "byte": ("u8", "unsigned char", 1, 1),
    "signed char": ("i8", "signed char", 1, 1),
    "unsigned char": ("u8", "unsigned char", 1, 1),
    "short": ("i16", "short", 2, 2),
    "unsigned short": ("u16", "unsigned short", 2, 2),
    "vec3_t": ("Vec3", "qvm_vec3_t", 12, 4),
    "qboolean": ("i32", "int", 4, 4),
    "qhandle_t": ("i32", "int", 4, 4),
    "cvarHandle_t": ("i32", "int", 4, 4),
    "trType_t": ("i32", "int", 4, 4),
    "refEntityType_t": ("i32", "int", 4, 4),
    "glDriverType_t": ("i32", "int", 4, 4),
    "glHardwareType_t": ("i32", "int", 4, 4),
    "textureCompression_t": ("i32", "int", 4, 4),
}


def _strip_c_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return re.sub(r"//.*", "", text)


def _harvest_defines() -> dict[str, str]:
    defines: dict[str, str] = {}
    for rel in SHARED_DEFINE_HEADERS:
        text = (ROOT / rel).read_text()
        for m in re.finditer(r"(?m)^#define[ \t]+([A-Za-z_]\w*)(\()?([^\n]*)",
                             text):
            name, paren, value = m.group(1), m.group(2), m.group(3)
            if paren:  # function-like macro, not a constant
                continue
            value = _strip_c_comments(value).strip()
            if value and name not in defines:
                defines[name] = value
    return defines


def _eval_const_expr(expr: str, defines: dict[str, str],
                     seen: tuple[str, ...] = ()) -> int:
    """Evaluate an integer constant expression over harvested defines."""
    def ev(node) -> int:
        if isinstance(node, ast.Expression):
            return ev(node.body)
        if isinstance(node, ast.Constant) and isinstance(node.value, int):
            return node.value
        if isinstance(node, ast.Name):
            if node.id in seen:
                raise ValueError(f"constant {node.id} is defined circularly")
            if node.id not in defines:
                raise ValueError(f"unknown constant {node.id} in {expr!r}")
            return _eval_const_expr(defines[node.id], defines,
                                    seen + (node.id,))
        if isinstance(node, ast.UnaryOp):
            val = ev(node.operand)
            if isinstance(node.op, ast.USub):
                return -val
            if isinstance(node.op, ast.UAdd):
                return val
            if isinstance(node.op, ast.Invert):
                return ~val
        if isinstance(node, ast.BinOp):
            left, right = ev(node.left), ev(node.right)
            ops = {ast.Add: left + right, ast.Sub: left - right,
                   ast.Mult: left * right, ast.LShift: left << right,
                   ast.RShift: left >> right, ast.BitOr: left | right,
                   ast.BitAnd: left & right, ast.BitXor: left ^ right,
                   ast.Mod: left % right}
            if type(node.op) in ops:
                return ops[type(node.op)]
            if isinstance(node.op, ast.Div):
                # C integer division truncates toward zero.
                return abs(left) // abs(right) * (1 if (left < 0) == (right < 0) else -1)
        raise ValueError(f"unsupported constant expression {expr!r}")
    return ev(ast.parse(expr, mode="eval"))


def parse_c_struct_fields(text: str, c_name: str,
                          known_types: set[str]) -> list[tuple[str, str, list[str]]]:
    """Harvest (field type, field name, array dimension exprs) in order."""
    end_marker = f"}} {c_name};"
    if end_marker not in text:
        raise ValueError(f"{c_name} definition not found")
    end = text.index(end_marker)
    start = text.rindex("typedef struct", 0, end)
    brace = text.index("{", start, end)
    body = _strip_c_comments(text[brace + 1:end])
    if "#" in body:
        raise ValueError(f"{c_name}: preprocessor line inside struct body")
    fields = []
    # Longest type name first so "signed char" wins over "char".
    type_names = sorted(known_types, key=len, reverse=True)
    for decl in body.split(";"):
        decl = " ".join(decl.split())
        if not decl:
            continue
        for c_type in type_names:
            if decl.startswith(c_type + " "):
                declarators = decl[len(c_type) + 1:]
                break
        else:
            raise ValueError(
                f"{c_name}: unsupported field declaration {decl!r}; "
                "pointer, long, double, and unregistered struct fields "
                "have no word-size-independent layout here")
        for declarator in declarators.split(","):
            m = re.fullmatch(r"\s*([A-Za-z_]\w*)((?:\[[^\]]+\])*)\s*",
                             declarator)
            if not m:
                raise ValueError(
                    f"{c_name}: unsupported declarator {declarator!r} "
                    "(bitfields and pointer declarators are not generated)")
            dims = re.findall(r"\[([^\]]+)\]", m.group(2))
            fields.append((c_type, m.group(1), dims))
    if not fields:
        raise ValueError(f"{c_name}: no fields harvested")
    return fields


def rust_field_name(c_name: str) -> str:
    """C field name to Rust snake_case: ownerNum -> owner_num,
    eType -> e_type, shaderRGBA -> shader_rgba, type -> type_."""
    name = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", c_name)
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name).lower()
    if name in RUST_KEYWORDS:
        name += "_"
    return name


def _align_up(value: int, alignment: int) -> int:
    return (value + alignment - 1) // alignment * alignment


def shared_type_layouts(table: dict) -> tuple[dict[str, dict], list[str]]:
    """Harvest and lay out every registered shared type, in registry
    order. A nested registered type must appear before its users."""
    errors: list[str] = []
    layouts: dict[str, dict] = {}
    section = table.get("shared_types")
    if not section or not section.get("types"):
        return {}, ["missing shared_types section in trap_signatures.json"]
    registry = section["types"]
    known_types = set(SHARED_LEAF_TYPES) | {t["c_name"] for t in registry}
    defines = _harvest_defines()
    header_cache: dict[str, str] = {}
    for entry in registry:
        c_name = entry["c_name"]
        if c_name in layouts:
            errors.append(f"shared type {c_name}: duplicate registry entry")
            continue
        header = entry["header"]
        if header not in header_cache:
            header_cache[header] = (ROOT / header).read_text()
        try:
            raw_fields = parse_c_struct_fields(
                header_cache[header], c_name, known_types)
        except ValueError as e:
            errors.append(f"shared type {c_name} ({header}): {e}")
            continue
        fields = []
        offset = 0
        alignment = 1
        ok = True
        for c_type, field_name, dim_exprs in raw_fields:
            try:
                dims = [_eval_const_expr(d, defines) for d in dim_exprs]
            except ValueError as e:
                errors.append(f"shared type {c_name}.{field_name}: {e}")
                ok = False
                break
            if c_type in SHARED_LEAF_TYPES:
                rust_base, c_base, base_size, base_align = \
                    SHARED_LEAF_TYPES[c_type]
            elif c_type in layouts:
                nested = layouts[c_type]
                rust_base = nested["rust_name"]
                c_base = f"qvm_{c_type}"
                base_size, base_align = nested["size"], nested["align"]
            else:
                errors.append(
                    f"shared type {c_name}.{field_name}: nested type "
                    f"{c_type} is registered after its user; "
                    "registry order is dependency order")
                ok = False
                break
            count = 1
            for dim in dims:
                count *= dim
            offset = _align_up(offset, base_align)
            rust_type = rust_base
            for dim in reversed(dims):
                rust_type = f"[{rust_type}; {dim}]"
            fields.append({
                "c_name": field_name,
                "rust_name": rust_field_name(field_name),
                "c_type": c_type,
                "c_base": c_base,
                "rust_type": rust_type,
                "dims": dims,
                "offset": offset,
                "size": base_size * count,
            })
            offset += base_size * count
            alignment = max(alignment, base_align)
        if not ok:
            continue
        layouts[c_name] = {
            "c_name": c_name,
            "rust_name": rust_alias(c_name),
            "header": header,
            "size": _align_up(offset, alignment),
            "align": alignment,
            "fields": fields,
            "entry": entry,
        }
    return layouts, errors


def validate_shared_types(table: dict) -> list[str]:
    layouts, errors = shared_type_layouts(table)
    for entry in table.get("shared_types", {}).get("types", []):
        c_name = entry["c_name"]
        if entry.get("coverage") != "full":
            errors.append(
                f"shared type {c_name}: coverage {entry.get('coverage')!r} "
                "is not generated; only full field coverage is supported, "
                "an opaque region needs an explicit ledger design first")
        layout = layouts.get(c_name)
        if layout is None:
            continue
        if layout["size"] != entry["size"]:
            errors.append(
                f"shared type {c_name}: harvested size {layout['size']} "
                f"!= registry size {entry['size']} ({entry['header']})")
        by_c_name = {f["c_name"]: f for f in layout["fields"]}
        if len(by_c_name) != len(layout["fields"]):
            errors.append(f"shared type {c_name}: duplicate field name")
        rust_names = [f["rust_name"] for f in layout["fields"]]
        if len(set(rust_names)) != len(rust_names):
            errors.append(
                f"shared type {c_name}: Rust field name collision in "
                f"{sorted(rust_names)}")
        for field_name, pinned in entry.get("key_offsets", {}).items():
            field = by_c_name.get(field_name)
            if field is None:
                errors.append(
                    f"shared type {c_name}: key offset field "
                    f"{field_name} not in harvested fields")
            elif field["offset"] != pinned:
                errors.append(
                    f"shared type {c_name}.{field_name}: harvested "
                    f"offset {field['offset']} != registry key offset "
                    f"{pinned}")
    return errors


def _shared_layouts_or_raise(table: dict) -> dict[str, dict]:
    errors = validate_shared_types(table)
    if errors:
        raise ValueError("; ".join(errors))
    layouts, _ = shared_type_layouts(table)
    return layouts


def _shared_banner(kind: str) -> list[str]:
    return [
        f"Generated {kind}. Do not edit by hand.",
        "Field definitions: the C header named on each type, harvested",
        "by harness/checks/qvm-traps/gen_trap_table.py. Registry and",
        "pinned sizes: trap_signatures.json (shared_types section).",
        "Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py",
    ]


def generate_shared_types_rs(table: dict) -> str:
    layouts = _shared_layouts_or_raise(table)
    lines = [f"//! {line}" for line in _shared_banner("shared struct types")]
    lines += [
        "//!",
        "//! Field lists are harvested from the C header named on each",
        "//! type; that header is the one definition and the registry in",
        "//! trap_signatures.json pins the size and key offsets. Field",
        "//! names are the snake_case of the C names (the C field `type`",
        "//! is `type_` here). Enum, handle, and qboolean fields are i32",
        "//! with the C type kept as a comment; char buffers are c_char.",
        "//! Every field is plain numeric data, so Default is all zero",
        "//! bytes. Sizes and every field offset are asserted below and",
        "//! proven against the real C headers by shared_types_assert.c.",
        "",
        "#![allow(dead_code)]",
        "",
        "pub type Vec3 = [f32; 3];",
        "",
    ]
    for layout in layouts.values():
        rust_name = layout["rust_name"]
        lines.append(
            f"/// {layout['c_name']} ({layout['header']}), "
            f"{layout['size']} bytes, full field coverage.")
        lines.append("#[repr(C)]")
        lines.append("#[derive(Clone, Copy)]")
        lines.append(f"pub struct {rust_name} {{")
        for field in layout["fields"]:
            comment = ""
            if field["c_type"] not in ("int", "float", "char", "byte",
                                       "signed char", "unsigned char",
                                       "short", "unsigned short"):
                comment = f" // {field['c_type']}"
            lines.append(
                f"    pub {field['rust_name']}: {field['rust_type']},"
                f"{comment}")
        lines.append("}")
        lines.append("")
        lines.append(f"impl Default for {rust_name} {{")
        lines.append("    fn default() -> Self {")
        lines.append("        // SAFETY: every field is plain numeric data")
        lines.append("        // (integers, floats, arrays, nested shared")
        lines.append("        // types), so all zero bytes is a valid value.")
        lines.append("        unsafe { core::mem::zeroed() }")
        lines.append("    }")
        lines.append("}")
        lines.append("")
        lines.append("const _: () = {")
        lines.append(
            f"    assert!(core::mem::size_of::<{rust_name}>() "
            f"== {layout['size']});")
        lines.append(
            f"    assert!(core::mem::align_of::<{rust_name}>() "
            f"== {layout['align']});")
        for field in layout["fields"]:
            lines.append(
                f"    assert!(core::mem::offset_of!({rust_name}, "
                f"{field['rust_name']}) == {field['offset']});")
        lines.append("};")
        lines.append("")
    return "\n".join(lines)


def generate_shared_types_h(table: dict) -> str:
    layouts = _shared_layouts_or_raise(table)
    lines = ["/*"] + [f" * {line}" for line in _shared_banner(
        "shared struct types (C)")] + [" */"]
    lines += [
        "/*",
        " * Field lists are harvested from the C header named on each",
        " * type. Names carry a qvm_ prefix so this header can be",
        " * included beside the real headers, which is how",
        " * shared_types_assert.c proves the layouts match. Enum,",
        " * handle, and qboolean fields are int here with the original",
        " * C type kept as a comment.",
        " */",
        "#ifndef VM_SHARED_TYPES_H",
        "#define VM_SHARED_TYPES_H",
        "",
        "#include <stddef.h>",
        "",
        "typedef float qvm_vec3_t[3];",
        "",
    ]
    for layout in layouts.values():
        c_name = layout["c_name"]
        qvm_name = f"qvm_{c_name}"
        lines.append(
            f"/* {c_name} ({layout['header']}), {layout['size']} bytes, "
            "full field coverage. */")
        lines.append("typedef struct {")
        for field in layout["fields"]:
            dims = "".join(f"[{dim}]" for dim in field["dims"])
            comment = ""
            if field["c_base"] != field["c_type"]:
                comment = f" /* {field['c_type']} */"
            lines.append(
                f"\t{field['c_base']} {field['c_name']}{dims};{comment}")
        lines.append(f"}} {qvm_name};")
        lines.append(
            f'_Static_assert(sizeof({qvm_name}) == {layout["size"]}, '
            f'"{qvm_name} size");')
        lines.append(
            f'_Static_assert(_Alignof({qvm_name}) == {layout["align"]}, '
            f'"{qvm_name} alignment");')
        for field in layout["fields"]:
            lines.append(
                f"_Static_assert(offsetof({qvm_name}, {field['c_name']}) "
                f'== {field["offset"]}, '
                f'"{qvm_name}.{field["c_name"]} offset");')
        lines.append("")
    lines += ["#endif /* VM_SHARED_TYPES_H */", ""]
    return "\n".join(lines)


def generate_shared_types_assert_c(table: dict) -> str:
    layouts = _shared_layouts_or_raise(table)
    lines = ["/*"] + [f" * {line}" for line in _shared_banner(
        "shared type layout assertions")] + [" */"]
    lines += [
        "/*",
        " * Proves the generated shared types match the real C headers:",
        " * size, alignment, and every field offset. Compile from the",
        " * repository root with:",
        " *   cc -std=c11 -Iengine/code",
        " *      -Iharness/checks/qvm-traps/generated",
        " *      harness/checks/qvm-traps/generated/shared_types_assert.c",
        " *      -o /tmp/shared_types_assert",
        " */",
        "#include <stddef.h>",
        "",
        '#include "qcommon/q_shared.h"',
        '#include "game/g_public.h"',
        '#include "cgame/cg_public.h"',
        '#include "renderercommon/tr_types.h"',
        '#include "shared_types.h"',
        "",
    ]
    for layout in layouts.values():
        c_name = layout["c_name"]
        qvm_name = f"qvm_{c_name}"
        lines.append(
            f"_Static_assert(sizeof({qvm_name}) == sizeof({c_name}), "
            f'"{c_name} size");')
        lines.append(
            f"_Static_assert(_Alignof({qvm_name}) == _Alignof({c_name}), "
            f'"{c_name} alignment");')
        for field in layout["fields"]:
            lines.append(
                f"_Static_assert(offsetof({qvm_name}, {field['c_name']}) "
                f"== offsetof({c_name}, {field['c_name']}), "
                f'"{c_name}.{field["c_name"]} offset");')
        lines.append("")
    lines += ["int main(void) { return 0; }", ""]
    return "\n".join(lines)


def generated_outputs(table: dict) -> dict[Path, str]:
    outputs = {OUT_HEADER: generate_header(table)}
    for mod_name in ("game", "cgame", "ui"):
        outputs[GENERATED_DIR / f"{mod_name}_syscalls.asm"] = \
            generate_asm(table, mod_name)
        outputs[GENERATED_DIR / f"{mod_name}_trap_prototypes.h"] = \
            generate_c_prototypes(table, mod_name)
        outputs[GENERATED_DIR / f"{mod_name}_traps.rs"] = \
            generate_rust_bindings(table, mod_name)
    outputs[GENERATED_DIR / "shared_types.rs"] = \
        generate_shared_types_rs(table)
    outputs[GENERATED_DIR / "shared_types.h"] = \
        generate_shared_types_h(table)
    outputs[GENERATED_DIR / "shared_types_assert.c"] = \
        generate_shared_types_assert_c(table)
    return outputs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--check",
        action="store_true",
        help="Validate trap_signatures.json against every hand layer and"
             " check generated outputs are up to date",
    )
    args = ap.parse_args()

    table = json.loads(TABLE_JSON.read_text())
    errors = validate_all(table)
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        return 1

    outputs = generated_outputs(table)
    counts = {m: len(table["modules"][m]["traps"]) for m in ("game", "cgame", "ui")}
    if args.check:
        for path, content in outputs.items():
            if not path.exists():
                print(f"ERROR: missing {path}", file=sys.stderr)
                return 1
            if path.read_text() != content:
                print(
                    f"ERROR: {path} is out of date; run {Path(__file__).name}",
                    file=sys.stderr,
                )
                return 1
        print(f"trap table check ok: {counts}")
        return 0

    for path, content in outputs.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
        print(f"generated {path.relative_to(ROOT)} ({len(content)} bytes)")
    print(f"trap counts: {counts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
