# Emscripten removal campaign plan

Approved by Ryan 2026-12-25, with amendments recorded below. This
campaign removes Emscripten, SDL, libc, and the binder from the wasm
product, targeting everything outside botlib. Botlib (8.2) runs in
parallel in its own campaign; the final flip waits for it.

Guiding rule (Ryan, 2026-12-25): remove bloat, keep what is needed,
rewrite the engine around 2026 capabilities rather than 1999
assumptions. The Emscripten build system is the example of that
bloat: a general POSIX machine emulated so the program never has to
redesign its boundaries. A dependency earns its place by solving a
hard problem the product actually has, at a cost proportionate to
what is used, without dictating the architecture.

## Decisions

- Replacement shape: raw `wasm32-unknown-unknown`, hand-written JS
  host, no wasm-bindgen/web-sys/js-sys (already banned in
  `rust/guardrails.toml` for generating JS). `rust/host-web` is the
  product crate; async arrivals (fetch, storage, microphone,
  DataChannel) queue in JS and are delivered as step inputs, never
  re-entering the engine. The 7.2 transport contract survives
  unchanged: browser datagrams over an unordered/unreliable
  WebRTC DataChannel adapter, native UDP in `host-native`, signaling
  outside the engine.
- SDL: dropped from the wasm product in favor of a tight host-web
  adapter against browser APIs (canvas/WebGL2, DOM input, Gamepad
  API, AudioWorklet). SDL stays available for a future native
  client behind the same platform contract; the native client and
  the sdl2-versus-sdl3 Rust binding choice are postponed because no
  native client exists now. Any future SDL binding is scoped
  outside the product lockfile so it cannot leak into the wasm
  build. `sdl_*.c` stays in the tree as reference until then.
- PC script parser (`l_precomp.c`, `l_script.c`): ported by the
  botlib campaign into a shared `rust/script` crate. This campaign
  consumes it like everyone else; it is out of scope here.
- Codecs: Vorbis decode, Opus encode/decode, and JPEG encode are
  measured as crate candidates and brought to Ryan individually
  under the dependency rules in `rust/DEPENDENCIES.md`, rather than
  written by default. JPEG decode is already Rust.
- HTTP redirect download: cut. It is off in the current Emscripten
  product (`USE_HTTP` forced off); in-protocol download stays and
  embedders can prefetch packs.
- Polished native dedicated executable: deferred. Dedicated-mode
  behavior is covered through UDP remote clients; master/authorize
  reachability stays an explicit transport capability.
- Size budget: undecided (Ryan, 2026-12-25). Wasm and JS sizes are
  reported every milestone and gate nothing until Ryan sets a
  budget. E6 brings measured release numbers and options; no
  budget formula is assumed.
- Named cuts: autoupdater, CD key, PID file, DLL loading, OpenAL,
  GL1, FreeType. Everything else retained outside botlib ports;
  nothing is kept as C in the wasm product.

## Inventory at approval

Measured on the 7.2 tip (`82f1416`) merged with main (`1ae0434`).

- Emscripten provides: C compiler/linker via CMake
  (`-sTOTAL_MEMORY=256MB`, `-sSTACK_SIZE=5MB`, WebGL 1-2,
  `EXPORT_ES6`, exported `FS`/`addRunDependency`/
  `removeRunDependency`/`UTF8ToString`), the SDL2 port
  (`-sUSE_SDL=2`), musl libc and POSIX emulation (MEMFS, sockets,
  `setjmp`/`longjmp`, `emscripten_set_main_loop`), GLES entry
  points, and the MEMFS shell that fetches pk3s before `main`.
  No `EM_JS`, `EM_ASM`, pthreads, or asyncify in product source.
  Preload is off. Curl, OpenAL, FreeType, and zlib are not in the
  product build.
- Host imports: 445 in `rust/wasm-imports.txt`, mostly Emscripten
  GL and SDL/libc plumbing. The binder calls 56 `gl*` imports.
- Binder: builds for `wasm32-unknown-emscripten`, strips
  `compiler_builtins` so C and Rust share Emscripten's, allocates
  through C `malloc`. Seam ledger at the 7.2 tip before M7.3
  deletion commits: 328 crossings, 97 retired, 101 legacy-renderer
  seams for checks only. Botlib owns 12 crossings.
- Retained C outside botlib: 8.1 UI/console/cinematics about
  4,200 lines; VoIP/Mumble glue plus opus/opusfile; AVI 669 lines;
  platform/common/shims roughly 24,000 lines. Third-party C
  compiled into the product: libogg, libvorbis, opus, opusfile,
  JPEG encoder subset of jpeg-9f.
- Harness shape: smoke/playback rewrite `ioquake3.html` to capture
  the module promise, inject demos and configs through the config
  JSON, and read screenshots out of MEMFS through exported `FS`.
  47 checks build the binder; 81 use `emcc` for differential C
  drivers. Product Emscripten removal and check-lane Emscripten
  removal are separable; checks re-root crates-native as their
  seams delete, keeping case volume, faults, and negative tests.
  No check is deleted to make the binder deletable.

## Milestones

- E0: boundary ledger, host contract scaffold that compiles, fake
  JS host tests, plan/progress docs landed first.
- E1: host-web beside the product: allocator, exports/imports, web
  shell prototype, storage/fetch completion queue.
- E2: 8.1 console, UI host, cinematics. Consumes `rust/script`
  from the botlib campaign.
- E3: 8.3 VoIP/Mumble, 8.4 AVI, codec dependency spikes and ports.
- E4: platform/common/files/VM/sound/renderer shims internalize;
  SDL leaves the wasm product.
- E5: binder deletion outside botlib; check re-rooting.
- E6: release/harness split, measured size numbers and budget
  options for Ryan, carried proofs below.
- E7: final flip after botlib lands: Emscripten, CMake, SDL, and
  libc leave the product build, emsdk leaves setup and CI,
  `binder/` deletes whole, left/right screenshots in the PR.

Ryan verdict gates: this plan (approved), any new third-party
dependency, the size budget when he chooses to set one, the final
flip, and deletion. Routine slice verdicts do not idle for him.
Check-ins every 15-20 minutes on short slices, hourly on long
work. Nothing launches detached without a wired completion signal.

## Collisions and merge order

This campaign branches from the 7.2 tip merged with main, in its
own worktree (`~/workspace/idtech3-emscripten`, branch
`emscripten-removal-campaign`). It touches nothing in
`client_host`, `binder`, `client.cmake`, or `common.c` until 7.2
merges; E0, E1, codec spikes, and check re-roots are parallel-safe
before that. Botlib owns `engine/code/botlib`, `sv_bot_rust.c`, its
12 seams, the runner/viewer, and the `rust/script` port. Shared
files (`binder/seams.toml`, generated stats, Cargo locks,
architecture and campaign-state docs, `rust/guardrails.toml`) merge
main-first, campaign second. Final E7 waits for both 7.2 and
botlib on main.

## Carried items

- S8 virtual-clock: E6 real-build stall-injection test, 130ms
  threshold untouched. If it cannot pass honestly it escalates
  rather than loosening.
- Staged missing-pak download and browser-cache save/load
  roundtrip: end-to-end against a staged product server in E6,
  before the final flip.
- Dedicated server: covered through UDP remote clients; polished
  native executable deferred per decision above.

## Known defect flags

- `rust/client` `MAX_KEYS` is 356 while C `keycodes.h` computes
  `MAX_KEYS` 372 (`K_PAD0_A` 340, `K_CONSOLE` 371). Pad and
  console keys above 355 are ignored by the Rust input path.
  E2 owns the fix with the console/UI key delivery work; E0 only
  names it.
