#!/usr/bin/env python3
"""Phase 2.1 virtual clock oracle.

Verifies all acceptance criteria for Phase 2.1 on the candidate Wasm build:

1. One virtual clock under Sys_Milliseconds serves CG_MILLISECONDS,
   G_MILLISECONDS, UI_MILLISECONDS, and GAME_INIT's Com_Milliseconds()
   seed argument when the harness asks (+set harness_seed N / +set
   harness_vclock <ms>).
2. Guests seeded from these values (both server qagame.qvm and client
   cgame.qvm) produce the exact same random stream across two runs even
   under an injected 180ms real wall-clock stall — including client-side
   sound effects (CG_S_STARTLOCALSOUND -> HARNESS_LEDGER sound events).
3. Different harness_seed values produce distinct deterministic streams.
4. Normal play (no harness_seed / harness_vclock) keeps the real clock
   (tracks the injected 180ms real wall-clock stall).
5. With --negative-test: proves disabling the virtual clock (+set
   harness_vclock 0, simulating an unpinned/stub clock) causes the guest
   RNG + client-side effects check to fail under a wall-clock stall.
"""
from __future__ import annotations

import argparse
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
    OP_ADD,
    OP_ARG,
    OP_BAND,
    OP_BXOR,
    OP_ENTER,
    OP_EQ,
    OP_GTI,
    OP_LEAVE,
    OP_LOAD4,
    OP_LOCAL,
    OP_NE,
    OP_POP,
    OP_STORE4,
    QvmAsm,
    emit_print_cstr,
    emit_print_hex32_fn,
    emit_q3_rand_step,
    i32,
)

# Public ABI constants from engine/code/{game/g,cgame/cg,ui/ui}_public.h
G_PRINT = 0
G_MILLISECONDS = 2
G_LOCATE_GAME_DATA = 15
GAME_INIT = 0
GAME_RUN_FRAME = 8

CG_PRINT = 0
CG_MILLISECONDS = 2
CG_S_STARTLOCALSOUND = 29
CG_S_REGISTERSOUND = 34
CG_INIT = 0
CG_DRAW_ACTIVE_FRAME = 3
CHAN_LOCAL_SOUND = 5

UI_API_VERSION = 6
UI_GETAPIVERSION = 0
UI_INIT = 1
UI_REFRESH = 5
UI_SET_ACTIVE_MENU = 7
UI_PRINT = 1
UI_MILLISECONDS = 2
UI_KEY_SETCATCHER = 41
KEYCATCH_UI = 2

SFX_A = "sound/feedback/1_frag.wav"
SFX_B = "sound/feedback/2_frags.wav"

RENDER_CMDS = [
    "+set r_mode -1", "+set r_customwidth 800", "+set r_customheight 600",
    "+set r_postProcess 0", "+set r_hdr 0", "+set r_normalMapping 0",
    "+set r_specularMapping 0", "+set r_deluxeMapping 0",
    "+set r_shadows 0", "+set r_picmip 2",
]

# Injects a 180ms synchronous wall-clock stall on the 5th animation frame.
STALL_INIT_SCRIPT = """
(() => {
  const origRAF = window.requestAnimationFrame.bind(window);
  let rafCount = 0;
  window.requestAnimationFrame = (cb) => origRAF((ts) => {
    rafCount++;
    if (rafCount === 5) {
      const t0 = performance.now();
      while (performance.now() - t0 < 180) {}
    }
    cb(ts);
  });
})();
"""


def build_game_probe_qvm() -> bytes:
    """Synthetic qagame.qvm seeded from GAME_INIT randomSeed & G_MILLISECONDS."""
    asm = QvmAsm(min_mem=0x40000)
    gentities = asm.alloc_data(16 * 1024)  # 16 entities x 1024B stride
    clients = asm.alloc_data(8 * 1024)     # 8 clients x 1024B stride
    rng_state = asm.alloc_i32(0)
    frame_cnt = asm.alloc_i32(0)
    tmp_ms = asm.alloc_i32(0)
    tmp_seed = asm.alloc_i32(0)

    frame = 64
    asm.emit(OP_ENTER, frame)

    # command == GAME_INIT?
    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(GAME_INIT)
    asm.branch(OP_EQ, "on_game_init")

    # command == GAME_RUN_FRAME?
    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(GAME_RUN_FRAME)
    asm.branch(OP_EQ, "on_game_frame")

    # All other exports (GAME_CLIENT_CONNECT returns NULL=0 -> allow)
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    # ---- GAME_INIT(levelTime, randomSeed, restart) ----
    asm.label("on_game_init")
    # Register valid shared entity & client storage with the server host.
    asm.const_i32(gentities)
    asm.emit(OP_ARG, 8)
    asm.const_i32(16)
    asm.emit(OP_ARG, 12)
    asm.const_i32(1024)
    asm.emit(OP_ARG, 16)
    asm.const_i32(clients)
    asm.emit(OP_ARG, 20)
    asm.const_i32(1024)
    asm.emit(OP_ARG, 24)
    asm.call_trap(G_LOCATE_GAME_DATA)
    asm.emit(OP_POP)

    # Save randomSeed (arg1 = frame + 16, supplied by Com_Milliseconds()).
    asm.const_i32(tmp_seed)
    asm.emit(OP_LOCAL, frame + 16)
    asm.emit(OP_LOAD4)
    asm.emit(OP_STORE4)

    # Query G_MILLISECONDS (supplied by Sys_Milliseconds()).
    asm.const_i32(tmp_ms)
    asm.call_trap(G_MILLISECONDS)
    asm.emit(OP_STORE4)

    # Seed guest PRNG from randomSeed (exact same pattern as Q3 g_main.c).
    asm.const_i32(rng_state)
    asm.const_i32(tmp_seed)
    asm.emit(OP_LOAD4)
    asm.emit(OP_STORE4)

    # Print VCLOCK_G_INIT seed=<hex> gms=<hex> r0=<hex> r1=<hex> r2=<hex> r3=<hex>
    emit_print_cstr(asm, G_PRINT, "VCLOCK_G_INIT seed=")
    asm.const_i32(tmp_seed)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("g_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, G_PRINT, " gms=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("g_hex32")
    asm.emit(OP_POP)
    for idx in range(4):
        emit_print_cstr(asm, G_PRINT, f" r{idx}=")
        emit_q3_rand_step(asm, rng_state)
        asm.emit(OP_ARG, 8)
        asm.call_label("g_hex32")
        asm.emit(OP_POP)
    emit_print_cstr(asm, G_PRINT, "\n")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    # ---- GAME_RUN_FRAME(levelTime) ----
    asm.label("on_game_frame")
    # frame_cnt++
    asm.const_i32(frame_cnt)
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(1)
    asm.emit(OP_ADD)
    asm.emit(OP_STORE4)

    # Only log first 8 frames
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(8)
    asm.branch(OP_GTI, "g_frame_done")

    asm.const_i32(tmp_ms)
    asm.call_trap(G_MILLISECONDS)
    asm.emit(OP_STORE4)

    # Mix G_MILLISECONDS into guest PRNG and step it
    asm.const_i32(rng_state)
    asm.const_i32(rng_state)
    asm.emit(OP_LOAD4)
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_BXOR)
    asm.emit(OP_STORE4)

    emit_print_cstr(asm, G_PRINT, "VCLOCK_G_FRAME n=")
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("g_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, G_PRINT, " gms=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("g_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, G_PRINT, " rng=")
    emit_q3_rand_step(asm, rng_state)
    asm.emit(OP_ARG, 8)
    asm.call_label("g_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, G_PRINT, "\n")

    asm.label("g_frame_done")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    emit_print_hex32_fn(asm, "g_hex32", G_PRINT)
    return asm.build()


def build_cgame_probe_qvm() -> bytes:
    """Synthetic cgame.qvm seeded from CG_MILLISECONDS, driving sound effects."""
    asm = QvmAsm(min_mem=0x20000)
    rng_state = asm.alloc_i32(0)
    frame_cnt = asm.alloc_i32(0)
    tmp_ms = asm.alloc_i32(0)
    tmp_rng = asm.alloc_i32(0)
    sfx_a = asm.alloc_i32(0)
    sfx_b = asm.alloc_i32(0)

    frame = 64
    asm.emit(OP_ENTER, frame)

    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(CG_INIT)
    asm.branch(OP_EQ, "on_cg_init")

    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(CG_DRAW_ACTIVE_FRAME)
    asm.branch(OP_EQ, "on_cg_frame")

    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    # ---- CG_INIT ----
    asm.label("on_cg_init")
    # Register two real sounds for PRNG-driven client-side effects.
    asm.const_i32(sfx_a)
    asm.const_lit(SFX_A)
    asm.emit(OP_ARG, 8)
    asm.const_i32(0)
    asm.emit(OP_ARG, 12)
    asm.call_trap(CG_S_REGISTERSOUND)
    asm.emit(OP_STORE4)

    asm.const_i32(sfx_b)
    asm.const_lit(SFX_B)
    asm.emit(OP_ARG, 8)
    asm.const_i32(0)
    asm.emit(OP_ARG, 12)
    asm.call_trap(CG_S_REGISTERSOUND)
    asm.emit(OP_STORE4)

    # Seed guest PRNG from CG_MILLISECONDS.
    asm.const_i32(tmp_ms)
    asm.call_trap(CG_MILLISECONDS)
    asm.emit(OP_STORE4)

    asm.const_i32(rng_state)
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_STORE4)

    emit_print_cstr(asm, CG_PRINT, "VCLOCK_CG_INIT cgms=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("cg_hex32")
    asm.emit(OP_POP)
    for idx in range(4):
        emit_print_cstr(asm, CG_PRINT, f" r{idx}=")
        emit_q3_rand_step(asm, rng_state)
        asm.emit(OP_ARG, 8)
        asm.call_label("cg_hex32")
        asm.emit(OP_POP)
    emit_print_cstr(asm, CG_PRINT, "\n")

    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    # ---- CG_DRAW_ACTIVE_FRAME ----
    asm.label("on_cg_frame")
    asm.const_i32(frame_cnt)
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(1)
    asm.emit(OP_ADD)
    asm.emit(OP_STORE4)

    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(8)
    asm.branch(OP_GTI, "cg_frame_done")

    asm.const_i32(tmp_ms)
    asm.call_trap(CG_MILLISECONDS)
    asm.emit(OP_STORE4)

    # Mix CG_MILLISECONDS into guest PRNG and draw a random number
    asm.const_i32(rng_state)
    asm.const_i32(rng_state)
    asm.emit(OP_LOAD4)
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_BXOR)
    asm.emit(OP_STORE4)

    asm.const_i32(tmp_rng)
    emit_q3_rand_step(asm, rng_state)
    asm.emit(OP_STORE4)

    # Client-side effect chosen by guest PRNG bit 0: start local sound A or B
    asm.const_i32(tmp_rng)
    asm.emit(OP_LOAD4)
    asm.const_i32(1)
    asm.emit(OP_BAND)
    asm.const_i32(0)
    asm.branch(OP_NE, "play_sfx_b")

    asm.const_i32(sfx_a)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.const_i32(CHAN_LOCAL_SOUND)
    asm.emit(OP_ARG, 12)
    asm.call_trap(CG_S_STARTLOCALSOUND)
    asm.emit(OP_POP)
    asm.const_label("after_sfx")
    asm.emit(10)  # OP_JUMP

    asm.label("play_sfx_b")
    asm.const_i32(sfx_b)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.const_i32(CHAN_LOCAL_SOUND)
    asm.emit(OP_ARG, 12)
    asm.call_trap(CG_S_STARTLOCALSOUND)
    asm.emit(OP_POP)

    asm.label("after_sfx")
    emit_print_cstr(asm, CG_PRINT, "VCLOCK_CG_FRAME n=")
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("cg_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, CG_PRINT, " cgms=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("cg_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, CG_PRINT, " rng=")
    asm.const_i32(tmp_rng)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("cg_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, CG_PRINT, " fx=")
    asm.const_i32(tmp_rng)
    asm.emit(OP_LOAD4)
    asm.const_i32(1)
    asm.emit(OP_BAND)
    asm.emit(OP_ARG, 8)
    asm.call_label("cg_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, CG_PRINT, "\n")

    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(8)
    asm.branch(OP_NE, "cg_frame_done")
    emit_print_cstr(asm, CG_PRINT, "VCLOCK_CG_DONE\n")

    asm.label("cg_frame_done")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    emit_print_hex32_fn(asm, "cg_hex32", CG_PRINT)
    return asm.build()


def build_ui_clock_probe_qvm() -> bytes:
    """Synthetic ui.qvm logging UI_MILLISECONDS on UI_INIT and 10 UI_REFRESH ticks."""
    asm = QvmAsm(min_mem=0x20000)
    frame_cnt = asm.alloc_i32(0)
    tmp_ms = asm.alloc_i32(0)

    frame = 64
    asm.emit(OP_ENTER, frame)

    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_GETAPIVERSION)
    asm.branch(OP_EQ, "on_api")

    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_INIT)
    asm.branch(OP_EQ, "on_init")

    asm.emit(OP_LOCAL, frame + 8)
    asm.emit(OP_LOAD4)
    asm.const_i32(UI_REFRESH)
    asm.branch(OP_EQ, "on_refresh")

    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_api")
    asm.const_i32(UI_API_VERSION)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_init")
    # Enable KEYCATCH_UI so SCR_UpdateScreen invokes UI_REFRESH every frame.
    asm.const_i32(KEYCATCH_UI)
    asm.emit(OP_ARG, 8)
    asm.call_trap(UI_KEY_SETCATCHER)
    asm.emit(OP_POP)

    asm.const_i32(tmp_ms)
    asm.call_trap(UI_MILLISECONDS)
    asm.emit(OP_STORE4)
    emit_print_cstr(asm, UI_PRINT, "VCLOCK_UI_INIT uims=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("ui_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, UI_PRINT, "\n")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    asm.label("on_refresh")
    asm.const_i32(frame_cnt)
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(1)
    asm.emit(OP_ADD)
    asm.emit(OP_STORE4)

    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(10)
    asm.branch(OP_GTI, "ui_done")

    asm.const_i32(tmp_ms)
    asm.call_trap(UI_MILLISECONDS)
    asm.emit(OP_STORE4)

    emit_print_cstr(asm, UI_PRINT, "VCLOCK_UI_FRAME n=")
    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("ui_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, UI_PRINT, " uims=")
    asm.const_i32(tmp_ms)
    asm.emit(OP_LOAD4)
    asm.emit(OP_ARG, 8)
    asm.call_label("ui_hex32")
    asm.emit(OP_POP)
    emit_print_cstr(asm, UI_PRINT, "\n")

    asm.const_i32(frame_cnt)
    asm.emit(OP_LOAD4)
    asm.const_i32(10)
    asm.branch(OP_NE, "ui_done")
    emit_print_cstr(asm, UI_PRINT, "VCLOCK_UI_DONE\n")

    asm.label("ui_done")
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)

    emit_print_hex32_fn(asm, "ui_hex32", UI_PRINT)
    return asm.build()


def run_browser(dist: Path, injected_qvms: dict[str, bytes], cmds: list[str],
                stop_marker: str, stall: bool = False,
                timeout: int = 90) -> list[str]:
    """Run candidate Wasm build with injected MEMFS QVMs and optional rAF stall."""
    class QuietHandler(SimpleHTTPRequestHandler):
        def __init__(self, *a, **kw):
            super().__init__(*a, directory=str(dist), **kw)

        def log_message(self, _fmt, *_args):
            pass

    server = ThreadingHTTPServer(("127.0.0.1", 0), QuietHandler)
    port = server.server_address[1]
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()

    files = [{"src": "baseoa/harness.pk3", "dst": "/baseoa"}]
    for rel_path in injected_qvms:
        dst_dir = "/" + str(Path(rel_path).parent)
        files.append({"src": rel_path, "dst": dst_dir})
    harness_config = json.dumps({"baseoa": {"files": files}})
    url_args = "%20".join(
        c.replace("+", "%2b").replace(" ", "%20").replace(";", "%3b")
        for c in cmds
    )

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
            if stall:
                page.add_init_script(STALL_INIT_SCRIPT)
            page.on("console", lambda m: console.append(m.text))
            page.on("pageerror", lambda e: console.append(f"PAGEERROR: {e}"))

            def route(r):
                url = r.request.url
                for rel_path, blob in injected_qvms.items():
                    if url.endswith("/" + rel_path):
                        r.fulfill(body=blob,
                                  content_type="application/octet-stream")
                        return
                if url.endswith("ioquake3-config.json"):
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
                       "Sys_Error" in l or "ERROR:" in l for l in console):
                    break
            browser.close()
    finally:
        server.shutdown()
        server.server_close()
    return console


def extract_lines(console: list[str], prefix: str) -> list[str]:
    return [l[l.index(prefix):] for l in console if prefix in l]


def parse_kv_hex(line: str) -> dict[str, int]:
    return {
        k: i32(int(v, 16))
        for k, v in re.findall(r"(\w+)=([0-9a-fA-F]{8})", line)
    }


def extract_sound_events(console: list[str]) -> list[dict]:
    out = []
    for line in console:
        idx = line.find("HARNESS_LEDGER ")
        if idx >= 0:
            ev = json.loads(line[idx + 15:])
            if ev.get("type") == "sound":
                out.append(ev)
    return out


def check_cgame_demo_determinism(
    dist: Path, cg_qvm: bytes, seed: int, extra_cmds: list[str], timeout: int
) -> tuple[bool, dict]:
    """Run synthetic cgame.qvm on demo088-test1 twice (run2 has 180ms stall)."""
    cmds = list(RENDER_CMDS) + [
        "+set sv_pure 0",
        "+set fixedtime 50",
        "+set timedemo 1",
        f"+set harness_seed {seed}",
        "+set harness_ledger 1",
        *extra_cmds,
        "+demo demo088-test1",
    ]
    c1 = run_browser(dist, {"baseoa/vm/cgame.qvm": cg_qvm}, cmds,
                     "VCLOCK_CG_DONE", stall=False, timeout=timeout)
    c2 = run_browser(dist, {"baseoa/vm/cgame.qvm": cg_qvm}, cmds,
                     "VCLOCK_CG_DONE", stall=True, timeout=timeout)

    init1 = extract_lines(c1, "VCLOCK_CG_INIT ")
    init2 = extract_lines(c2, "VCLOCK_CG_INIT ")
    fr1 = extract_lines(c1, "VCLOCK_CG_FRAME ")
    fr2 = extract_lines(c2, "VCLOCK_CG_FRAME ")
    snd1 = extract_sound_events(c1)
    snd2 = extract_sound_events(c2)

    ok = (
        len(init1) == 1
        and init1 == init2
        and len(fr1) == 8
        and fr1 == fr2
        and len(snd1) == 8
        and snd1 == snd2
    )
    return ok, {
        "init_run1": init1,
        "init_run2": init2,
        "frames_run1": fr1,
        "frames_run2": fr2,
        "sound_events_run1": snd1,
        "sound_events_run2": snd2,
        "equal": ok,
    }


def check_live_server_and_client(
    dist: Path, g_qvm: bytes, cg_qvm: bytes, seed: int, timeout: int
) -> tuple[list[str], dict]:
    """Run live local server (qagame.qvm + cgame.qvm) twice (run2 has 180ms stall)."""
    cmds = list(RENDER_CMDS) + [
        "+set sv_pure 0",
        "+set fixedtime 50",
        f"+set harness_seed {seed}",
        "+set bot_enable 0",
        "+set sv_maxclients 4",
        "+map aggressor",
    ]
    qvms = {
        "baseoa/vm/qagame.qvm": g_qvm,
        "baseoa/vm/cgame.qvm": cg_qvm,
    }
    c1 = run_browser(dist, qvms, cmds, "VCLOCK_CG_DONE",
                     stall=False, timeout=timeout)
    c2 = run_browser(dist, qvms, cmds, "VCLOCK_CG_DONE",
                     stall=True, timeout=timeout)

    errors: list[str] = []
    for tag, con in (("run1", c1), ("run2", c2)):
        if any("PAGEERROR:" in l or "Sys_Error" in l or "ERROR:" in l for l in con):
            errors.append(f"live server {tag} hit error")

    g_init1 = extract_lines(c1, "VCLOCK_G_INIT ")
    g_init2 = extract_lines(c2, "VCLOCK_G_INIT ")
    g_fr1 = extract_lines(c1, "VCLOCK_G_FRAME ")
    g_fr2 = extract_lines(c2, "VCLOCK_G_FRAME ")
    cg_init1 = extract_lines(c1, "VCLOCK_CG_INIT ")
    cg_init2 = extract_lines(c2, "VCLOCK_CG_INIT ")
    cg_fr1 = extract_lines(c1, "VCLOCK_CG_FRAME ")
    cg_fr2 = extract_lines(c2, "VCLOCK_CG_FRAME ")

    if len(g_init1) != 1 or g_init1 != g_init2:
        errors.append(f"GAME_INIT mismatch: {g_init1} vs {g_init2}")
    if len(g_fr1) < 6 or g_fr1 != g_fr2:
        errors.append(f"GAME_RUN_FRAME mismatch: {len(g_fr1)} vs {len(g_fr2)}")
    if len(cg_init1) != 1 or cg_init1 != cg_init2:
        errors.append(f"CG_INIT mismatch: {cg_init1} vs {cg_init2}")
    if len(cg_fr1) != 8 or cg_fr1 != cg_fr2:
        errors.append(f"CG_DRAW_ACTIVE_FRAME mismatch: {len(cg_fr1)} vs {len(cg_fr2)}")

    # Verify ONE virtual clock serves GAME_INIT (Com_Milliseconds),
    # G_MILLISECONDS, and CG_MILLISECONDS monotonically.
    if g_init1 and cg_init1 and cg_fr1:
        gi = parse_kv_hex(g_init1[0])
        ci = parse_kv_hex(cg_init1[0])
        if gi["seed"] != gi["gms"]:
            errors.append(
                f"GAME_INIT randomSeed ({gi['seed']}) != G_MILLISECONDS ({gi['gms']})"
            )
        if ci["cgms"] < gi["gms"]:
            errors.append(
                f"CG_MILLISECONDS ({ci['cgms']}) went backwards vs G_MILLISECONDS ({gi['gms']})"
            )
        cg_ms = [parse_kv_hex(l)["cgms"] for l in cg_fr1]
        deltas = [b - a for a, b in zip(cg_ms, cg_ms[1:])]
        if any(d != 50 for d in deltas):
            errors.append(
                f"CG_MILLISECONDS did not step by exact 50ms per frame: ms={cg_ms} deltas={deltas}"
            )

    return errors, {
        "seed": seed,
        "g_init": g_init1,
        "g_frames": g_fr1,
        "cg_init": cg_init1,
        "cg_frames": cg_fr1,
    }


def check_normal_play_real_clock(
    dist: Path, ui_qvm: bytes, timeout: int
) -> tuple[list[str], dict]:
    """Verify normal play (no harness_seed / harness_vclock) keeps the real clock."""
    cmds = list(RENDER_CMDS) + ["+set sv_pure 0"]
    con = run_browser(dist, {"baseoa/vm/ui.qvm": ui_qvm}, cmds,
                      "VCLOCK_UI_DONE", stall=True, timeout=timeout)
    errors: list[str] = []
    if any("virtual clock enabled" in l for l in con):
        errors.append("normal play unexpectedly enabled virtual clock")
    fr = extract_lines(con, "VCLOCK_UI_FRAME ")
    if len(fr) < 10:
        errors.append(f"normal play captured only {len(fr)}/10 UI frames")
        return errors, {"frames": fr}
    ms = [parse_kv_hex(l)["uims"] for l in fr]
    deltas = [b - a for a, b in zip(ms, ms[1:])]
    max_delta = max(deltas) if deltas else 0
    # 180ms rAF stall must appear as a real-time jump (>= 130ms) in normal play.
    if max_delta < 130:
        errors.append(
            f"normal play did not observe real wall-clock stall (max delta {max_delta}ms < 130ms, ms={ms})"
        )
    return errors, {"ms": ms, "deltas": deltas, "max_delta": max_delta}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--out", default=str(ROOT / "harness" / "out" / "virtual-clock"))
    ap.add_argument("--timeout", type=int, default=90)
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--write-golden", action="store_true",
                    help="write the summary golden (see --golden-dir)")
    ap.add_argument("--golden-dir", type=Path,
                    help="directory holding virtual-clock-summary.json "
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

    g_qvm = build_game_probe_qvm()
    cg_qvm = build_cgame_probe_qvm()
    ui_qvm = build_ui_clock_probe_qvm()

    all_errors: list[str] = []
    report: dict = {}

    # 1. Live server + client (GAME_INIT Com_Milliseconds, G_MILLISECONDS, CG_MILLISECONDS)
    errs, live_1337 = check_live_server_and_client(dist, g_qvm, cg_qvm, 1337, args.timeout)
    all_errors.extend(errs)
    report["live_seed_1337"] = live_1337
    print(f"virtual-clock: live server+client (seed=1337, stall-immune): "
          f"{'PASS' if not errs else 'FAIL'}")

    # 2. Demo playback with cgame PRNG + client-side sound effects -> HARNESS_LEDGER
    ok_demo, demo_1337 = check_cgame_demo_determinism(
        dist, cg_qvm, 1337, [], args.timeout
    )
    if not ok_demo:
        all_errors.append("cgame demo determinism + client-side effects check failed")
    report["demo_cgame_seed_1337"] = demo_1337
    print(f"virtual-clock: demo cgame RNG + client-side sound effects (seed=1337): "
          f"{'PASS' if ok_demo else 'FAIL'} "
          f"({len(demo_1337['sound_events_run1'])} ledger sound events matched)")

    # 3. Different harness_seed (4242) must change clock base & guest RNG streams
    errs_4242, live_4242 = check_live_server_and_client(dist, g_qvm, cg_qvm, 4242, args.timeout)
    all_errors.extend(errs_4242)
    if live_1337["g_init"] == live_4242["g_init"]:
        all_errors.append("different harness_seed produced identical GAME_INIT output")
    if live_1337["cg_init"] == live_4242["cg_init"]:
        all_errors.append("different harness_seed produced identical CG_INIT output")
    report["live_seed_4242"] = live_4242
    print(f"virtual-clock: seed sensitivity (1337 vs 4242): "
          f"{'PASS' if live_1337['g_init'] != live_4242['g_init'] and live_1337['cg_init'] != live_4242['cg_init'] else 'FAIL'}")

    # 4. Normal play (no harness_seed / harness_vclock) must keep the real clock
    errs_norm, norm_rep = check_normal_play_real_clock(dist, ui_qvm, args.timeout)
    all_errors.extend(errs_norm)
    report["normal_play"] = norm_rep
    print(f"virtual-clock: normal play keeps real clock (max_delta={norm_rep.get('max_delta')}ms): "
          f"{'PASS' if not errs_norm else 'FAIL'}")

    # 5. Negative test: disabling virtual clock (+set harness_vclock 0) must FAIL
    if args.negative_test:
        ok_unpinned, neg_rep = check_cgame_demo_determinism(
            dist, cg_qvm, 1337, ["+set harness_vclock 0"], args.timeout
        )
        report["negative_unpinned"] = neg_rep
        if ok_unpinned:
            all_errors.append(
                "negative test failed: unpinned clock (harness_vclock 0) falsely passed determinism check"
            )
            print("virtual-clock: negative test FAIL (unpinned clock not caught)")
        else:
            print("virtual-clock: negative test PASS (unpinned clock divergence caught)")

    (out_dir / "report.json").write_text(json.dumps(report, indent=2) + "\n")

    if args.write_golden or args.golden_dir:
        # Counts + hashes of the deterministic parts only. normal_play
        # is real-clock timing (its pass/fail is the exit code) and
        # negative_unpinned is a fault run; neither can be golden-locked.
        deterministic = {k: report[k] for k in
                         ("live_seed_1337", "live_seed_4242",
                          "demo_cgame_seed_1337")}
        summary = {
            "scenario": "virtual-clock",
            "counts": {
                "live_1337_g_frames": len(live_1337["g_frames"]),
                "live_1337_cg_frames": len(live_1337["cg_frames"]),
                "live_4242_g_frames": len(live_4242["g_frames"]),
                "live_4242_cg_frames": len(live_4242["cg_frames"]),
                "demo_sound_events": len(demo_1337["sound_events_run1"]),
            },
            "trace_sha256": {
                k: hashlib.sha256(json.dumps(
                    v, sort_keys=True).encode()).hexdigest()
                for k, v in sorted(deterministic.items())},
        }
        golden_dir = (args.golden_dir or HERE).resolve()
        if args.write_golden:
            if all_errors:
                print("not writing summary golden due to errors")
            else:
                golden_dir.mkdir(parents=True, exist_ok=True)
                (golden_dir / "virtual-clock-summary.json").write_text(
                    json.dumps(summary, indent=2, sort_keys=True) + "\n")
                print(f"wrote {golden_dir / 'virtual-clock-summary.json'}")
        elif not (golden_dir / "virtual-clock-summary.json").is_file():
            all_errors.append(
                f"missing virtual-clock-summary.json in {golden_dir} "
                "(run with --write-golden)")
        else:
            want = json.loads(
                (golden_dir / "virtual-clock-summary.json").read_text())
            if want != summary:
                all_errors.append(
                    f"not the summary golden: {want} != {summary}")
            else:
                print("summary golden: same")

    if all_errors:
        for e in all_errors:
            print(f"  FAIL: {e}", file=sys.stderr)
        return 1

    print("virtual-clock: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
