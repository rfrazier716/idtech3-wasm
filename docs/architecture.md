# Architecture notes

## The QVM boundary

Three sandboxed modules (game, cgame, ui), ANSI C compiled by
q3lcc + q3asm to stack-machine bytecode. One entry point,
`vmMain(command, ...)`; host services via `trap_*` syscalls.
Memory is a masked data segment; guest code cannot touch host
memory. Same source can build native DLLs, but bytecode is the
portable, safe form and the one content packs ship.

In Wasm this is a VM in a VM: browser runs Wasm, Wasm runs the QVM
interpreter. Acceptable: interpreted code is only game logic;
rendering, collision, netcode, botlib are engine-native (Wasm).
Escape hatches if profiling ever demands: compile modules to Wasm
side modules, AOT-translate QVM to Wasm, or link statically.
Interpretation preserves "new shooter = new pk3".

## Engine responsibilities

Rendering (scene submission traps, engine draws), BSP collision,
snapshot netcode, sound, filesystem, input. Game modules decide
what exists; the engine decides how pixels get made.

## Known limits (extension targets)

- 1,024 entity cap, woven through snapshot encoding
- MD3 vertex animation (8,192 tris / 4,096 verts per surface,
  32 surfaces, 1,024 frames), no skeletal blending in stock Q3
- Fixed-function materials: diffuse + lightmap + blend stages,
  no PBR, no dynamic shadows
- BSP indoor visibility; outdoor maps fake it with fog/zoning
- Brush collision only; no rigid-body physics
- Botlib AAS tuned for humanoid arena agents

## Embedding API (contract with consumers)

- Create engine instance on a canvas
- Load content pack (pk3 URLs / bytes)
- Input: pointer lock, keyboard; gamepad later
- Transport: datagram send/receive callback (WebRTC DataChannel
  in the portal; WebSocket relay as fallback)
- Lifecycle: start/stop, resize, console command injection

## Rust port note

The Rust reimplementation rebuilds the needed function calls
directly (renderer, filesystem, netcode, VM) rather than relying on
the Emscripten bindings/POSIX emulation layer long-term. Emscripten
is Phase 0 scaffolding for the C engine; the Rust runtime targets
Wasm natively with explicit host imports (canvas/WebGPU, fetch,
datagram transport) behind the embedding API.
