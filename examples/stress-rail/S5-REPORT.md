# S5 report: right-angle color-coded zones

Ryan follow-up after watching the S4 recording (2026-12-26):
right angles and color coding so zone transitions read, plus
three refinements in the same slice: per-zone fps in the
recording/report, no camera clipping through rockets, and
smooth camera rotation through turns. Pins are in `spec.md`
(marked "S5 pin"); this report records what was built, the new
parity table, and re-measured primary perf. S4 numbers predate
the layout change.

## Design pins

- Layout: staircase E/N/E/N/E, centers (0,0), (512,512),
  (1024,1024), (1536,1536), (2048,2048); rooms 1024 along rail
  by 768 across, z [0,384] (sizes unchanged). Consecutive rooms
  overlap in a 384x384 corner square; floor/ceiling overlap
  belongs to the zone being left, walls only on the union
  perimeter, portal posts+lintel in the entered zone's trim
  color at each turn point. Pillars/cover falling inside
  another room are omitted (136 brushes, 154 caulk calls;
  regen byte-identical, map md5 6ea4ba534c46a5a0c96925700c489394;
  map2bsp unmodified, 437404-byte BSP, one leaf, so zone
  gating stays normative exactly as S0 reasoned).
- Local frame: all spawn/think equations are zone-local
  (u along rail, v left/CCW); even zones world=(cx+u, cy+v),
  odd zones world=(cx-v, cy+u); velocities likewise. Counts,
  allocation order, pool sizes, snapshot budgets unchanged.
- Rail: arc length s, segments 896/1024/1024/1024/896 =
  4864 total, so checkpoint ticks 70/150/230/310/380 and
  zone-entry timing are unchanged. Active zone =
  floor((s+128)/1024) clamped; boundary belongs to entered
  zone. qagame publishes active zone in `ps.stats[9]`.
- Colors: movers blue, grenades green, rockets orange,
  turrets purple, stress yellow (`spec.json zone_colors_rgb`),
  floor 0.45x / lower wall band 0.8x / trim 1.0x / ceiling
  0.25x via `scripts/stressrail.shader` ($whiteimage +
  rgbGen const, shipped in every pk3, no binary assets), HUD
  zone name in zone color in both cgams.
- Smooth turn: view yaw smoothstep over s in
  [boundary-128, boundary+128] (256 units = 1 s / 20 ticks at
  default speed, max 6.75 deg/tick, centered on corner),
  identical formula/order in both qagames; cgame interpolates
  origin/yaw between snapshots on top, so no snap can return.
  Checkpoint screenshots at boundary ticks show the diagonal
  mid-turn view (yaw 45).
- Rocket clearance: rocket lanes in two banks |v| in
  [96,320] (was -320..280 step 40 including v=0 on the rail);
  nearest lane 96 units lateral from the camera path.
  Stress-room center row likewise shifted +96 off the rail.
  Tick-150 screenshot shows rockets beside the camera, no
  near-plane clipping through models/trails.
- Smoke billboards use snapshot view yaw (else edge-on in
  northbound zones); flood volume center is zone 4 center.

## Parity (new table)

Four variants + rust-rust repeat, fixedtime, full OA assets,
local verify (`build/s5-verify`): STRESS VERIFY pass, identical
game/cgame lines every variant:

| tick | zone | game hash | cgame ents/particles/hash |
|---|---|---|---|
| 70 | 1 | e9840734 | 129 / 24 / 16a247e9 |
| 150 | 2 | 255d4496 | 80 / 48 / 87259d39 |
| 230 | 3 | 7b05d26a | 40 / 1784 / ca98df46 |
| 310 | 4 | 00a68bf4 | 247 / 0 / f2dbbc6b |
| 380 | 4 | f883c40e | 247 / 2048 / 0106a400 |

Screenshots byte-identical across variants at ticks
70/150/310/380; tick-230 shot differs per variant (capture
frame while moving, the ledgered S1a/S2 effect; final shot
identical, sha256 prefix 6567ea2391f20d5b). Visual check:
checkpoint screenshots inspected per zone; colors, colored
HUD, mid-turn diagonal view, and rocket clearance all read
clearly under software GL.

Checks: gen_spec --check/--self-test pass, verify --self-test
pass, sanity --quick clean, caulk regen byte-identical
(only the 5 expected T0_UNKNOWN_ENTITY for info_stress_zone).

Module sizes: C game 23124, cgame 15960; Rust game 237756,
cgame 140796 (ratios ~10.3x / 8.8x, reported not gated).

## Perf re-measurement (primary pair, GCP host)

Host instance-20261221-044228 woken via connector (already
RUNNING), lease touched, engine dist from S4 host build
(ioquake3.wasm sha256 prefix 36aea6ce120f2695, unchanged; S5
has no engine changes), pk3s built on host from the patched
tree (sizes match local), Firefox/llvmpipe software GL.
5 interleaved pairs c-c vs rust-rust, gate on, wall clock,
checkpoint game hashes match the table above in every run.
Caveat: absolute frame cost is host/software-GL specific
(rasterization sits in engine remainder); ratios and
instruction counts are the transferable claim, and a real-GPU
PC confirmation is still outstanding from S4.

Overall (tick 70-380 window, median of 5 runs): C median
6 ms / mean 11.09 ms, Rust median 9 ms / mean 14.62 ms;
mean ratio 1.32x (S4: 12.75 vs 16.43 ms, 1.29x; median
7 vs 10 ms). Both sustain real time: elapsed tick 70-380
15.50-15.53 s C, 15.50-15.56 s Rust. Rendered frames in
window ~990 C vs ~886 Rust.

Per-zone median frame work / median fps / rendered fps
(median of 5 runs per side; zone segment = checkpoint
arrival interval, movers = init to tick 70):

| zone | C median ms | C fps | C rendered fps | Rust median ms | Rust fps | Rust rendered fps |
|---|---|---|---|---|---|---|
| movers | 4 | 250 | 96 | 8 | 125 | 90 |
| grenades | 7 | 143 | 94 | 9 | 111 | 83 |
| rockets | 36 | 28 | 30 | 38 | 26 | 29 |
| turrets | 4 | 250 | 95 | 8 | 125 | 86 |
| stress | 19 | 53 | 32 | 23.5 | 43 | 27 |

Ryan's under-30fps observation confirmed and localized:
rockets is the slow zone on both sides (median 36/38 ms,
~28/26 fps; S4 straight layout measured 41/43 ms, ~24 fps),
stress room second (19/23.5 ms median but p95 41/61 ms and
rendered ~32/27 fps; S4 median 24/28 ms). S5 numbers are
somewhat faster than S4 in the heavy zones, consistent with
flat-color shaders and fewer pillars; the guest-cost ratio
is unchanged within noise. Median fps is 1000/median frame
work (whole-ms clock quantization); rendered fps counts
actual frames over the segment and is capped by pacing in
light zones.

## Recording v2

Side-by-side wall-clock recording re-made on the host, same
contract as S4 (start-synced at game-init, labeled, elapsed
overlay, sparkline under each side, no time-normalizing),
plus a per-zone median-fps strip in zone colors under each
sparkline. Finish from game-init: C 18.82 s, Rust 18.79 s;
no playtime divergence. File:
`~/workspace/your_files/stress-rail/stress-rail-side-by-side-v2.mp4`
(v1 kept), not committed.

## Unverified / carried

- Diagonals and gate overhead not re-run (primary pair only,
  per slice scope); S4 attribution stands.
- stress_all_zones_think still not exercised in-engine.
- S2 parity-report anomaly remains unexplained (S3/S4).
- Absolute fps has no real-GPU confirmation.
