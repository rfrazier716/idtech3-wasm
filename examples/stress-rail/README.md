# stress-rail

An on-rails stress-test example game for the idtech3-wasm engine,
in the push-cube mold: a CSS-video-stress-test-style rail ride
through five load zones (movers, bouncing grenades, rockets,
hitscan turrets, and a high-entity stress room), implemented twice
against one mechanical spec, once as a Rust guest on the QVM
libraries and once as a C guest on the generated headers under
q3lcc. Both run in the engine over OpenArena assets via
`fs_game=stressrail`, swapping only the guest modules, so frame
cost, module size, and state parity compare guest code quality and
nothing else.

Status: S0. Spec, map skeleton, and ceiling spikes are done
(`spec.md`, `S0-REPORT.md`). No guest logic exists yet. S1 adds
both guest scaffolds, the rail rider, the movers zone, and the
parity harness; S2 grenades and rockets; S3 the stress room and
effects flood; S4 measurement and report.

## Layout

- `spec.md` — the mechanical contract both implementations are
  written against. If the implementations disagree, the spec is
  fixed first.
- `spec.json` — shared constants, single source.
- `tools/gen_spec.py` — emits `generated/spec_constants.h` and
  `generated/spec_constants.rs` from `spec.json`; `--check` fails
  on drift, `--self-test` is the negative test.
- `generated/` — committed generated constants. Do not edit.
- `map/make-map.py` — authors the map by driving caulk
  (`~/workspace/caulk`, `CAULK_MCP` env override) over MCP; writes
  `map/stressrail.map` and `map/stressrail.caulk.json`, both
  committed. Re-run to regenerate.
- `entities.json` — entity manifest for `info_stress_zone`,
  following the `guest/template/entities.json` schema.
- `S0-REPORT.md` — ceiling spike evidence: caulk and map2bsp at
  scale, snapshot-cap behavior, asset verification, guest memory
  and q3asm ceilings.

## Build the map (S0)

From this directory:

```sh
python3 tools/gen_spec.py --check
python3 tools/gen_spec.py --self-test
python3 map/make-map.py
mkdir -p build
python3 ../push-cube/tools/map2bsp.py map/stressrail.map build/stressrail.bsp
python3 ../push-cube/tools/map2bsp.py --check build/stressrail.bsp
```

The BSP lands in `build/` (gitignored) and is never committed.
There is no pk3 or runnable game yet; that arrives with the S1
guest scaffolds.
