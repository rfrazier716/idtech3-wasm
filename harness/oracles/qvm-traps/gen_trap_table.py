#!/usr/bin/env python3
"""Generate engine/code/qcommon/vm_trap_table.h from trap_signatures.json.

Single source of truth: harness/oracles/qvm-traps/trap_signatures.json.
Also verifies that every trap in trap_signatures.json matches the C enum
values in g_public.h / cg_public.h / ui_public.h / qcommon.h and the
active switch cases in sv_game.c / cl_cgame.c / cl_ui.c.

Usage:
  python3 harness/oracles/qvm-traps/gen_trap_table.py          # write header
  python3 harness/oracles/qvm-traps/gen_trap_table.py --check  # verify only
"""
import argparse
import json
import os
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
# The loop runs a trusted copy of this oracle against another source tree.
ROOT = Path(os.environ.get("ORACLE_TREE") or HERE.parent.parent.parent)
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
    lines.append(" * Source of truth: harness/oracles/qvm-traps/trap_signatures.json")
    lines.append(" * Regenerate: python3 harness/oracles/qvm-traps/gen_trap_table.py")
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


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument(
        "--check",
        action="store_true",
        help="Validate trap_signatures.json and check vm_trap_table.h is up to date",
    )
    args = ap.parse_args()

    table = json.loads(TABLE_JSON.read_text())
    errors = validate_against_engine(table)
    if errors:
        for e in errors:
            print(f"ERROR: {e}", file=sys.stderr)
        return 1

    header = generate_header(table)
    if args.check:
        if not OUT_HEADER.exists():
            print(f"ERROR: missing {OUT_HEADER}", file=sys.stderr)
            return 1
        existing = OUT_HEADER.read_text()
        if existing != header:
            print(
                f"ERROR: {OUT_HEADER} is out of date; run {Path(__file__).name}",
                file=sys.stderr,
            )
            return 1
        counts = {m: len(table["modules"][m]["traps"]) for m in ("game", "cgame", "ui")}
        print(f"trap table check ok: {counts}")
        return 0

    OUT_HEADER.write_text(header)
    counts = {m: len(table["modules"][m]["traps"]) for m in ("game", "cgame", "ui")}
    print(f"generated {OUT_HEADER} ({len(header)} bytes): {counts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
