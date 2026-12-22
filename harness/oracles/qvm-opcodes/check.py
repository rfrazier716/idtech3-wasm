#!/usr/bin/env python3
"""Phase 2.4 QVM opcode semantics oracle.

Builds a synthetic ui.qvm in memory (no committed binaries), injects it into
MEMFS at /baseoa/vm/ui.qvm on the candidate Wasm build (dist/ioquake3.wasm),
and executes it inside headless Firefox/llvmpipe to verify:

1. OP_CVFI on positive, negative, halfway (ties-to-even), exact boundary,
   out-of-range, +/-Inf, and NaN inputs — matching the C Wasm build's
   lrintf (f32.nearest + i32.trunc_sat_f32_s), documented as the accepted
   divergence from desktop x86 truncation (Ryan, 2026-12-19).
2. Signed/unsigned division and modulo edge cases:
   - OP_DIVI(i32::MIN, -1) == i32::MIN (wrapping)
   - OP_MODI(i32::MIN, -1) == 0
   - Normal signed/unsigned division & remainder sanity checks
3. Oversized and negative shifts (OP_LSH, OP_RSHI, OP_RSHU):
   - Shift count masked to 5 bits (& 31), matching Wasm i32.shl/shr_s/shr_u.
4. Integer division/modulo by zero (OP_DIVI, OP_DIVU, OP_MODI, OP_MODU):
   - Raises a clean VM runtime fault (Com_Error ERR_DROP), never an uncaught
     Wasm RuntimeError trap, and the engine recovers cleanly after each fault.
5. With --negative-test: proves the verifier rejects desktop-truncating
   OP_CVFI, non-saturating out-of-range OP_CVFI, wrong i32::MIN/-1, wrong
   oversized shift masking, unguarded Wasm traps, and silent div-by-zero stubs.
"""
from __future__ import annotations

import argparse
import functools
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent

from qvm_asm import (  # noqa: E402
    OPCODE_NAMES,
    OP_ARG,
    OP_CALL,
    OP_CONST,
    OP_CVFI,
    OP_DIVI,
    OP_DIVU,
    OP_ENTER,
    OP_EQ,
    OP_LEAVE,
    OP_LOAD1,
    OP_LOAD4,
    OP_LOCAL,
    OP_LSH,
    OP_MODI,
    OP_MODU,
    OP_NE,
    OP_POP,
    OP_RSHI,
    OP_RSHU,
    QvmAsm,
    emit_print_cstr,
    emit_print_hex32_fn,
    f32_bits,
    i32,
    u32,
)

# ui_public.h constants
UI_API_VERSION = 6
UI_GETAPIVERSION = 0
UI_INIT = 1
UI_SHUTDOWN = 2
UI_CONSOLE_COMMAND = 8
UI_PRINT = 1
UI_ARGV = 11

INT32_MIN = -2147483648
INT32_MAX = 2147483647

# (name, float_bits_u32, expected_wasm_i32, desktop_x86_note)
CVFI_CASES: list[tuple[str, int, int, str]] = [
    # Zeroes
    ("cvfi_pos_zero", 0x00000000, 0, "0"),
    ("cvfi_neg_zero", 0x80000000, 0, "0"),
    # Positive non-halfway
    ("cvfi_pos_0.1", f32_bits(0.1), 0, "0"),
    ("cvfi_pos_0.4", f32_bits(0.4), 0, "0"),
    ("cvfi_pos_below_half", 0x3EFFFFFF, 0, "0"),
    ("cvfi_pos_above_half", 0x3F000001, 1, "0 (diverges)"),
    ("cvfi_pos_0.6", f32_bits(0.6), 1, "0 (diverges)"),
    ("cvfi_pos_0.9", f32_bits(0.9), 1, "0 (diverges)"),
    ("cvfi_pos_1.4", f32_bits(1.4), 1, "1"),
    ("cvfi_pos_1.6", f32_bits(1.6), 2, "1 (diverges)"),
    ("cvfi_pos_42.75", f32_bits(42.75), 43, "42 (diverges)"),
    ("cvfi_pos_tiny", f32_bits(1e-30), 0, "0"),
    # Negative non-halfway
    ("cvfi_neg_0.1", f32_bits(-0.1), 0, "0"),
    ("cvfi_neg_0.4", f32_bits(-0.4), 0, "0"),
    ("cvfi_neg_below_half", 0xBEFFFFFF, 0, "0"),
    ("cvfi_neg_above_half", 0xBF000001, -1, "0 (diverges)"),
    ("cvfi_neg_0.6", f32_bits(-0.6), -1, "0 (diverges)"),
    ("cvfi_neg_0.9", f32_bits(-0.9), -1, "0 (diverges)"),
    ("cvfi_neg_1.4", f32_bits(-1.4), -1, "-1"),
    ("cvfi_neg_1.6", f32_bits(-1.6), -2, "-1 (diverges)"),
    ("cvfi_neg_42.75", f32_bits(-42.75), -43, "-42 (diverges)"),
    ("cvfi_neg_tiny", f32_bits(-1e-30), 0, "0"),
    # Halfway (IEEE-754 ties-to-even)
    ("cvfi_half_pos_0.5", f32_bits(0.5), 0, "0"),
    ("cvfi_half_pos_1.5", f32_bits(1.5), 2, "1 (diverges)"),
    ("cvfi_half_pos_2.5", f32_bits(2.5), 2, "2"),
    ("cvfi_half_pos_3.5", f32_bits(3.5), 4, "3 (diverges)"),
    ("cvfi_half_pos_4.5", f32_bits(4.5), 4, "4"),
    ("cvfi_half_neg_0.5", f32_bits(-0.5), 0, "0"),
    ("cvfi_half_neg_1.5", f32_bits(-1.5), -2, "-1 (diverges)"),
    ("cvfi_half_neg_2.5", f32_bits(-2.5), -2, "-2"),
    ("cvfi_half_neg_3.5", f32_bits(-3.5), -4, "-3 (diverges)"),
    ("cvfi_half_neg_4.5", f32_bits(-4.5), -4, "-4"),
    # Boundaries, out-of-range, +/-Inf, NaN (saturating via i32.trunc_sat_f32_s)
    ("cvfi_max_exact_f32", 0x4EFFFFFF, 2147483520, "2147483520"),
    ("cvfi_2p31", 0x4F000000, INT32_MAX, "INT32_MIN on x86 (diverges)"),
    ("cvfi_2p32", f32_bits(4294967296.0), INT32_MAX, "INT32_MIN on x86 (diverges)"),
    ("cvfi_pos_1e20", f32_bits(1e20), INT32_MAX, "INT32_MIN on x86 (diverges)"),
    ("cvfi_pos_f32_max", 0x7F7FFFFF, INT32_MAX, "INT32_MIN on x86 (diverges)"),
    ("cvfi_pos_inf", 0x7F800000, INT32_MAX, "INT32_MIN on x86 (diverges)"),
    ("cvfi_min_near_f32", 0xCEFFFFFF, -2147483520, "-2147483520"),
    ("cvfi_neg_2p31", 0xCF000000, INT32_MIN, "INT32_MIN"),
    ("cvfi_neg_below_min", 0xCF000001, INT32_MIN, "INT32_MIN"),
    ("cvfi_neg_2p32", f32_bits(-4294967296.0), INT32_MIN, "INT32_MIN"),
    ("cvfi_neg_1e20", f32_bits(-1e20), INT32_MIN, "INT32_MIN"),
    ("cvfi_neg_f32_max", 0xFF7FFFFF, INT32_MIN, "INT32_MIN"),
    ("cvfi_neg_inf", 0xFF800000, INT32_MIN, "INT32_MIN"),
    ("cvfi_pos_qnan", 0x7FC00000, 0, "INT32_MIN on x86 (diverges)"),
    ("cvfi_neg_qnan", 0xFFC00000, 0, "INT32_MIN on x86 (diverges)"),
    ("cvfi_payload_nan", 0x7FC12345, 0, "INT32_MIN on x86 (diverges)"),
    ("cvfi_snan", 0x7F800001, 0, "INT32_MIN on x86 (diverges)"),
]

# Binary integer opcode test cases: (name, opcode, lhs_i32, rhs_i32, expected_i32)
BIN_CASES: list[tuple[str, int, int, int, int]] = [
    # i32::MIN / -1 and i32::MIN % -1
    ("divi_min_neg1", OP_DIVI, INT32_MIN, -1, INT32_MIN),
    ("modi_min_neg1", OP_MODI, INT32_MIN, -1, 0),
    # Signed/unsigned div/mod sanity
    ("divi_neg7_2", OP_DIVI, -7, 2, -3),
    ("modi_neg7_2", OP_MODI, -7, 2, -1),
    ("divi_7_neg2", OP_DIVI, 7, -2, -3),
    ("modi_7_neg2", OP_MODI, 7, -2, 1),
    ("divi_neg7_neg2", OP_DIVI, -7, -2, 3),
    ("modi_neg7_neg2", OP_MODI, -7, -2, -1),
    ("divi_min_2", OP_DIVI, INT32_MIN, 2, -1073741824),
    ("modi_min_2", OP_MODI, INT32_MIN, 2, 0),
    ("divu_max_2", OP_DIVU, -1, 2, 0x7FFFFFFF),
    ("modu_max_2", OP_MODU, -1, 2, 1),
    ("divu_min_max", OP_DIVU, INT32_MIN, -1, 0),
    ("modu_min_max", OP_MODU, INT32_MIN, -1, INT32_MIN),
    # Oversized & negative left shifts (OP_LSH: shift & 31)
    ("lsh_1_0", OP_LSH, 1, 0, 1),
    ("lsh_1_31", OP_LSH, 1, 31, INT32_MIN),
    ("lsh_1_32", OP_LSH, 1, 32, 1),
    ("lsh_1_33", OP_LSH, 1, 33, 2),
    ("lsh_1_63", OP_LSH, 1, 63, INT32_MIN),
    ("lsh_1_64", OP_LSH, 1, 64, 1),
    ("lsh_1_neg1", OP_LSH, 1, -1, INT32_MIN),
    ("lsh_1_neg31", OP_LSH, 1, -31, 2),
    ("lsh_1_neg32", OP_LSH, 1, -32, 1),
    ("lsh_1_min", OP_LSH, 1, INT32_MIN, 1),
    ("lsh_neg1_1", OP_LSH, -1, 1, -2),
    ("lsh_neg1_33", OP_LSH, -1, 33, -2),
    # Oversized & negative arithmetic right shifts (OP_RSHI: shift & 31)
    ("rshi_neg16_1", OP_RSHI, -16, 1, -8),
    ("rshi_neg16_32", OP_RSHI, -16, 32, -16),
    ("rshi_neg16_33", OP_RSHI, -16, 33, -8),
    ("rshi_neg16_63", OP_RSHI, -16, 63, -1),
    ("rshi_neg16_neg1", OP_RSHI, -16, -1, -1),
    ("rshi_neg16_neg31", OP_RSHI, -16, -31, -8),
    ("rshi_neg16_min", OP_RSHI, -16, INT32_MIN, -16),
    ("rshi_max_31", OP_RSHI, INT32_MAX, 31, 0),
    ("rshi_min_31", OP_RSHI, INT32_MIN, 31, -1),
    ("rshi_min_32", OP_RSHI, INT32_MIN, 32, INT32_MIN),
    # Oversized & negative logical right shifts (OP_RSHU: shift & 31)
    ("rshu_min_1", OP_RSHU, INT32_MIN, 1, 0x40000000),
    ("rshu_min_31", OP_RSHU, INT32_MIN, 31, 1),
    ("rshu_min_32", OP_RSHU, INT32_MIN, 32, INT32_MIN),
    ("rshu_min_33", OP_RSHU, INT32_MIN, 33, 0x40000000),
    ("rshu_min_63", OP_RSHU, INT32_MIN, 63, 1),
    ("rshu_min_neg1", OP_RSHU, INT32_MIN, -1, 1),
    ("rshu_min_neg31", OP_RSHU, INT32_MIN, -31, 0x40000000),
    ("rshu_min_min", OP_RSHU, INT32_MIN, INT32_MIN, INT32_MIN),
    ("rshu_neg1_31", OP_RSHU, -1, 31, 1),
    ("rshu_neg1_32", OP_RSHU, -1, 32, -1),
]

# Division/modulo-by-zero fault cases: (cmd_char, name, opcode, lhs, rhs, expected_err_substr)
FAULT_CASES: list[tuple[str, str, int, int, int, str]] = [
    ("1", "divi_42_0", OP_DIVI, 42, 0, "division by zero"),
    ("2", "divi_0_0", OP_DIVI, 0, 0, "division by zero"),
    ("3", "divu_42_0", OP_DIVU, 42, 0, "division by zero"),
    ("4", "modi_42_0", OP_MODI, 42, 0, "division by zero"),
    ("5", "modu_42_0", OP_MODU, 42, 0, "division by zero"),
]


def build_opcode_test_qvm() -> bytes:
    """Assemble synthetic ui.qvm exercising every opcode case dynamically."""
    asm = QvmAsm()
    cmd_buf = asm.alloc_data(32)
    # Scratch slots in data memory so inputs are loaded dynamically (never folded).
    slot_a = asm.alloc_i32(0)
    slot_b = asm.alloc_i32(0)

    # Entry point: vmMain(command, arg0, ...)
    frame = 64
    asm.emit(OP_ENTER, frame)

    # command == UI_GETAPIVERSION?
    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_GETAPIVERSION)
    asm.branch(OP_EQ, "on_get_api_version")

    # command == UI_INIT?
    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_INIT)
    asm.branch(OP_EQ, "on_init")

    # command == UI_CONSOLE_COMMAND?
    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_CONSOLE_COMMAND)
    asm.branch(OP_EQ, "on_console_cmd")

    # Default (UI_SHUTDOWN, UI_REFRESH, UI_IS_FULLSCREEN, etc.) -> return 0
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_get_api_version")
    asm.const_i32(UI_API_VERSION)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_init")
    emit_print_cstr(asm, UI_PRINT, "OPTEST_UI_READY\n")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_console_cmd")
    # UI_ARGV(0, cmd_buf, 32)
    asm.const_i32(0)
    asm.emit(OP_ARG, 8)
    asm.const_i32(cmd_buf)
    asm.emit(OP_ARG, 12)
    asm.const_i32(32)
    asm.emit(OP_ARG, 16)
    asm.call_trap(UI_ARGV)
    asm.emit(OP_POP)

    # Check cmd_buf[0] == 'f'
    asm.const_i32(cmd_buf)
    asm.emit(OP_LOAD1)
    asm.const_i32(ord("f"))
    asm.branch(OP_NE, "cmd_unhandled")

    # Dispatch on cmd_buf[1]
    asm.const_i32(cmd_buf + 1)
    asm.emit(OP_LOAD1)
    asm.const_i32(ord("v"))
    asm.branch(OP_EQ, "run_value_tests")

    asm.const_i32(cmd_buf + 1)
    asm.emit(OP_LOAD1)
    asm.const_i32(ord("r"))
    asm.branch(OP_EQ, "cmd_recovered")

    for ch, name, *_rest in FAULT_CASES:
        asm.const_i32(cmd_buf + 1)
        asm.emit(OP_LOAD1)
        asm.const_i32(ord(ch))
        asm.branch(OP_EQ, f"fault_{name}")

    asm.label("cmd_unhandled")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    asm.label("cmd_recovered")
    emit_print_cstr(asm, UI_PRINT, "OPTEST_RECOVERED\n")
    asm.const_i32(1)
    asm.emit(OP_LEAVE, frame)

    # ---- Value tests (OP_CVFI + i32::MIN/-1 + div/mod + shifts) ----
    asm.label("run_value_tests")
    for name, bits, _exp, _note in CVFI_CASES:
        # Store float bits to guest memory then load back before OP_CVFI
        asm.const_i32(slot_a)
        asm.const_u32(bits)
        asm.emit(OP_STORE4 := 32)
        emit_print_cstr(asm, UI_PRINT, f"OPTEST_VAL {name} ")
        asm.const_i32(slot_a)
        asm.emit(OP_LOAD4)
        asm.emit(OP_CVFI)
        asm.emit(OP_ARG, 8)
        asm.call_label("print_hex32")
        asm.emit(OP_POP)
        emit_print_cstr(asm, UI_PRINT, "\n")

    for name, op, lhs, rhs, _exp in BIN_CASES:
        asm.const_i32(slot_a)
        asm.const_i32(lhs)
        asm.emit(32)  # OP_STORE4
        asm.const_i32(slot_b)
        asm.const_i32(rhs)
        asm.emit(32)  # OP_STORE4
        emit_print_cstr(asm, UI_PRINT, f"OPTEST_VAL {name} ")
        asm.const_i32(slot_a)
        asm.emit(OP_LOAD4)
        asm.const_i32(slot_b)
        asm.emit(OP_LOAD4)
        asm.emit(op)
        asm.emit(OP_ARG, 8)
        asm.call_label("print_hex32")
        asm.emit(OP_POP)
        emit_print_cstr(asm, UI_PRINT, "\n")

    emit_print_cstr(asm, UI_PRINT, "OPTEST_VAL_DONE\n")
    asm.const_i32(1)
    asm.emit(OP_LEAVE, frame)

    # ---- Fault tests (division/modulo by zero -> clean ERR_DROP) ----
    for _ch, name, op, lhs, rhs, _sub in FAULT_CASES:
        asm.label(f"fault_{name}")
        emit_print_cstr(asm, UI_PRINT, f"OPTEST_FAULT_BEGIN {name}\n")
        asm.const_i32(slot_a)
        asm.const_i32(lhs)
        asm.emit(32)
        asm.const_i32(slot_b)
        asm.const_i32(rhs)
        asm.emit(32)
        asm.const_i32(slot_a)
        asm.emit(OP_LOAD4)
        asm.const_i32(slot_b)
        asm.emit(OP_LOAD4)
        asm.emit(op)
        asm.emit(OP_ARG, 8)
        asm.call_label("print_hex32")
        asm.emit(OP_POP)
        emit_print_cstr(asm, UI_PRINT, f" OPTEST_FAULT_ESCAPED {name}\n")
        asm.const_i32(1)
        asm.emit(OP_LEAVE, frame)

    emit_print_hex32_fn(asm, "print_hex32", UI_PRINT)
    return asm.build()


def run_browser_qvm(dist: Path, qvm_bytes: bytes, cmds: list[str],
                    stop_marker: str, timeout: int = 90) -> list[str]:
    """Serve dist/ on an ephemeral port, inject /baseoa/vm/ui.qvm, collect console."""
    handler = functools.partial(SimpleHTTPRequestHandler, directory=str(dist))

    class QuietHandler(SimpleHTTPRequestHandler):
        def __init__(self, *a, **kw):
            super().__init__(*a, directory=str(dist), **kw)

        def log_message(self, _fmt, *_args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), QuietHandler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    url_args = "%20".join(
        c.replace("+", "%2b").replace(" ", "%20").replace(";", "%3b")
        for c in cmds
    )
    harness_config = json.dumps({
        "baseoa": {
            "files": [
                {"src": "baseoa/harness.pk3", "dst": "/baseoa"},
                {"src": "baseoa/vm/ui.qvm", "dst": "/baseoa/vm"},
            ]
        }
    })
    console: list[str] = []
    try:
        with sync_playwright() as p:
            browser = p.firefox.launch(
                headless=False,
                env={**os.environ, "LIBGL_ALWAYS_SOFTWARE": "1"},
                firefox_user_prefs={
                    "webgl.force-enabled": True,
                    "webgl.disabled": False,
                    "gfx.webrender.software": True,
                    "layers.acceleration.disabled": True,
                },
            )
            page = browser.new_page(viewport={"width": 800, "height": 600})
            page.on("console", lambda m: console.append(m.text))
            page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))

            def route(r):
                url = r.request.url
                if url.endswith("/baseoa/vm/ui.qvm"):
                    r.fulfill(body=qvm_bytes,
                              content_type="application/octet-stream")
                elif url.endswith("ioquake3-config.json"):
                    r.fulfill(body=harness_config,
                              content_type="application/json")
                else:
                    r.continue_()

            page.route("**/*", route)
            page.goto(
                f"http://127.0.0.1:{port}/ioquake3.html"
                f"?com_basegame=baseoa&args={url_args}"
            )
            deadline = time.time() + timeout
            while time.time() < deadline:
                page.wait_for_timeout(250)
                if any(stop_marker in l for l in console):
                    break
                if any("PAGEERROR:" in l or "CONTEXT_LOST" in l or
                       "Sys_Error" in l for l in console):
                    break
            browser.close()
    finally:
        server.shutdown()
        server.server_close()
    return console


def verify_console(console: list[str]) -> tuple[list[str], dict]:
    """Parse and verify console output. Returns (errors, results_dict)."""
    errors: list[str] = []

    pageerrors = [l for l in console if "PAGEERROR:" in l]
    if pageerrors:
        errors.append(f"uncaught JS/Wasm error(s): {pageerrors[:3]}")

    # 1. Parse OPTEST_VAL <name> <8-hex>
    observed: dict[str, int] = {}
    for line in console:
        m = re.search(r"OPTEST_VAL\s+(\S+)\s+([0-9a-fA-F]{8})\b", line)
        if m:
            observed[m.group(1)] = i32(int(m.group(2), 16))

    cvfi_records = []
    for name, bits, expected, desktop_note in CVFI_CASES:
        if name not in observed:
            errors.append(f"missing OP_CVFI result for {name}")
            continue
        got = observed[name]
        cvfi_records.append({
            "name": name,
            "input_bits": f"0x{bits:08x}",
            "wasm_i32": got,
            "expected_i32": expected,
            "desktop_x86": desktop_note,
            "ok": got == expected,
        })
        if got != expected:
            errors.append(
                f"OP_CVFI {name} (0x{bits:08x}): got {got}, expected {expected}"
            )

    bin_records = []
    for name, op, lhs, rhs, expected in BIN_CASES:
        if name not in observed:
            errors.append(f"missing result for {name}")
            continue
        got = observed[name]
        bin_records.append({
            "name": name,
            "op": OPCODE_NAMES[op],
            "lhs": lhs,
            "rhs": rhs,
            "wasm_i32": got,
            "expected_i32": expected,
            "ok": got == expected,
        })
        if got != expected:
            errors.append(
                f"{name} ({OPCODE_NAMES[op]} {lhs}, {rhs}): "
                f"got {got} (0x{u32(got):08x}), "
                f"expected {expected} (0x{u32(expected):08x})"
            )

    # 2. Verify every division/modulo-by-zero fault case in sequence
    fault_records = []
    escaped = [l for l in console if "OPTEST_FAULT_ESCAPED" in l]
    if escaped:
        errors.append(f"div-by-zero did not fault: {escaped}")

    for _ch, name, op, lhs, rhs, err_sub in FAULT_CASES:
        begin_idx = next(
            (idx for idx, l in enumerate(console)
             if f"OPTEST_FAULT_BEGIN {name}" in l),
            None,
        )
        if begin_idx is None:
            errors.append(f"fault case {name} never executed")
            fault_records.append({"name": name, "ok": False})
            continue
        # Look between begin_idx and the next OPTEST_FAULT_BEGIN or end
        end_idx = next(
            (idx for idx in range(begin_idx + 1, len(console))
             if "OPTEST_FAULT_BEGIN " in console[idx]),
            len(console),
        )
        window = console[begin_idx:end_idx]
        err_lines = [
            l for l in window
            if "ERROR:" in l and err_sub.lower() in l.lower()
        ]
        recovered = any("OPTEST_RECOVERED" in l for l in window)
        ok = bool(err_lines) and recovered
        if not err_lines:
            errors.append(
                f"fault case {name} missing ERR_DROP containing {err_sub!r}"
            )
        if not recovered:
            errors.append(f"fault case {name} did not recover cleanly")
        fault_records.append({
            "name": name,
            "op": OPCODE_NAMES[op],
            "lhs": lhs,
            "rhs": rhs,
            "error_line": err_lines[0] if err_lines else None,
            "recovered": recovered,
            "ok": ok,
        })

    if not any("OPTEST_ALL_DONE" in l for l in console):
        errors.append("did not reach OPTEST_ALL_DONE")

    return errors, {
        "cvfi": cvfi_records,
        "binary": bin_records,
        "faults": fault_records,
    }


def verify_opcode_enum_against_header() -> None:
    """Confirm qvm_asm.OPCODE_NAMES matches engine/code/qcommon/vm_local.h."""
    hdr = ROOT / "engine" / "code" / "qcommon" / "vm_local.h"
    if not hdr.is_file():
        return
    text = hdr.read_text()
    m = re.search(r"typedef enum \{(.*?)\} opcode_t;", text, re.S)
    assert m, "opcode_t enum not found in vm_local.h"
    body = re.sub(r"//[^\n]*", "", m.group(1))
    names = [tok.strip() for tok in body.split(",") if tok.strip()]
    if names != OPCODE_NAMES:
        raise AssertionError(
            f"OPCODE_NAMES mismatch vs vm_local.h: {len(names)} vs {len(OPCODE_NAMES)}"
        )


def run_negative_tests(good_console: list[str]) -> None:
    """Prove the verifier rejects broken OP_CVFI, shifts, div overflow, and traps."""
    # 1. Desktop-style truncating OP_CVFI (1.5 -> 1 instead of 2) must FAIL.
    mutated = [
        l.replace("OPTEST_VAL cvfi_half_pos_1.5 00000002",
                  "OPTEST_VAL cvfi_half_pos_1.5 00000001")
        for l in good_console
    ]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: truncating OP_CVFI was not rejected"

    # 2. Non-saturating out-of-range OP_CVFI (+Inf -> INT32_MIN) must FAIL.
    mutated = [
        l.replace("OPTEST_VAL cvfi_pos_inf 7fffffff",
                  "OPTEST_VAL cvfi_pos_inf 80000000")
        for l in good_console
    ]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: wrong +Inf OP_CVFI was not rejected"

    # 3. Wrong i32::MIN / -1 must FAIL.
    mutated = [
        l.replace("OPTEST_VAL divi_min_neg1 80000000",
                  "OPTEST_VAL divi_min_neg1 00000000")
        for l in good_console
    ]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: wrong i32::MIN/-1 was not rejected"

    # 4. Wrong oversized shift (1 << 33 -> 0 instead of 2) must FAIL.
    mutated = [
        l.replace("OPTEST_VAL lsh_1_33 00000002",
                  "OPTEST_VAL lsh_1_33 00000000")
        for l in good_console
    ]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: wrong oversized shift was not rejected"

    # 5. Unguarded Wasm RuntimeError trap on div-by-zero must FAIL.
    mutated = list(good_console) + ["PAGEERROR: RuntimeError: integer divide by zero"]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: uncaught Wasm trap was not rejected"

    # 6. Silent do-nothing div-by-zero stub (returns 0 without ERR_DROP) must FAIL.
    mutated = [
        l for l in good_console if "division by zero" not in l.lower()
    ] + ["00000000 OPTEST_FAULT_ESCAPED divi_42_0"]
    errs, _ = verify_console(mutated)
    assert errs, "negative test failed: silent div-by-zero stub was not rejected"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--out", default=str(ROOT / "harness" / "out" / "qvm-opcodes"))
    ap.add_argument("--timeout", type=int, default=90)
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--write-golden", action="store_true",
                    help="write the summary golden (see --golden-dir)")
    ap.add_argument("--golden-dir", type=Path,
                    help="directory holding qvm-opcodes-summary.json "
                         "(the corpus passes its t0 golden dir; without "
                         "it no summary is written or compared)")
    args = ap.parse_args()

    if (not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB")
            and shutil.which("xvfb-run")):
        env = {**os.environ, "HARNESS_XVFB": "1"}
        return subprocess.call(
            ["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
             sys.executable, str(Path(__file__).resolve())] + sys.argv[1:],
            env=env,
        )

    dist = Path(args.dist)
    out_dir = Path(args.out)
    out_dir.mkdir(parents=True, exist_ok=True)
    if not (dist / "ioquake3.wasm").is_file():
        print(f"missing {dist / 'ioquake3.wasm'}", file=sys.stderr)
        return 2

    verify_opcode_enum_against_header()
    qvm_bytes = build_opcode_test_qvm()
    script = "; ".join([
        "wait 2",
        "fv",
        "wait 2",
        "f1", "wait 5", "fr", "wait 2",
        "f2", "wait 5", "fr", "wait 2",
        "f3", "wait 5", "fr", "wait 2",
        "f4", "wait 5", "fr", "wait 2",
        "f5", "wait 5", "fr", "wait 2",
        "echo OPTEST_ALL_DONE",
    ])
    cmds = [
        "+set r_mode -1", "+set r_customwidth 800", "+set r_customheight 600",
        "+set r_postProcess 0", "+set r_hdr 0", "+set r_normalMapping 0",
        "+set r_specularMapping 0", "+set r_deluxeMapping 0",
        "+set r_shadows 0", "+set r_picmip 2",
        "+set sv_pure 0",
        "+set fixedtime 50",
        "+set harness_vclock 50",
        f"+{script}",
    ]

    console = run_browser_qvm(dist, qvm_bytes, cmds, "OPTEST_ALL_DONE",
                              timeout=args.timeout)
    (out_dir / "console.log").write_text("\n".join(console) + "\n")
    errors, results = verify_console(console)
    (out_dir / "opcode-results.json").write_text(
        json.dumps(results, indent=2) + "\n"
    )

    print(
        f"qvm-opcodes: cvfi={len(results['cvfi'])}/{len(CVFI_CASES)} "
        f"binary={len(results['binary'])}/{len(BIN_CASES)} "
        f"faults={sum(1 for r in results['faults'] if r['ok'])}/{len(FAULT_CASES)}"
    )
    if errors:
        for e in errors:
            print(f"  FAIL: {e}", file=sys.stderr)
        return 1

    if args.write_golden or args.golden_dir:
        # Counts + hash of the deterministic opcode results; the full
        # results stay in the out dir (opcode-results.json).
        canonical = json.dumps(results, sort_keys=True).encode()
        summary = {
            "scenario": "qvm-opcodes",
            "counts": {"cvfi": len(results["cvfi"]),
                       "binary": len(results["binary"]),
                       "faults": len(results["faults"]),
                       "faults_ok": sum(1 for r in results["faults"]
                                        if r["ok"])},
            "results_sha256": hashlib.sha256(canonical).hexdigest(),
        }
        golden_dir = (args.golden_dir or HERE).resolve()
        if args.write_golden:
            golden_dir.mkdir(parents=True, exist_ok=True)
            (golden_dir / "qvm-opcodes-summary.json").write_text(
                json.dumps(summary, indent=2, sort_keys=True) + "\n")
            print(f"wrote {golden_dir / 'qvm-opcodes-summary.json'}")
        elif not (golden_dir / "qvm-opcodes-summary.json").is_file():
            print(f"  FAIL: missing qvm-opcodes-summary.json in "
                  f"{golden_dir} (run with --write-golden)",
                  file=sys.stderr)
            return 1
        else:
            want = json.loads(
                (golden_dir / "qvm-opcodes-summary.json").read_text())
            if want != summary:
                print(f"  FAIL: not the summary golden: {want} != "
                      f"{summary}", file=sys.stderr)
                return 1
            print("summary golden: same")

    if args.negative_test:
        run_negative_tests(console)
        print("qvm-opcodes: negative tests PASS (6/6 fault injections caught)")

    print("qvm-opcodes: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
