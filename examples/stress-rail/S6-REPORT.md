# S6 report: zone-corner sightline defect fix

## Defect and root cause

Ryan spotted flashing lines and broken-looking geometry at
elapsed 10.8 s (turrets, tick ~276) in the v2 recording, identical
on both sides. It is not a renderer bug. It is the S5 map layout.

S5 placed zone centers 512 apart on both axes with rooms
1024x768, so consecutive rooms overlapped in a 384x384 corner.
Wall emission omitted any perimeter segment whose outward side
lay inside another room, which left that overlap corner open:
for turrets (center 1536,1536; rect x 1152-1920, y 1024-2048)
into stress (center 2048,2048; rect x 1536-2560, y 1664-2432),
the turret north/east wall segments and the stress south/west
segments inside the overlap x 1536-1920, y 1664-2048 were never
emitted. At tick ~276 the camera sits near (1536,1612) heading
north, looking straight through that full-height, 384-wide
opening into the stress room. The yellow pillars and floor in
the frame are stress-room geometry legitimately visible through
the opening, and the large beige surfaces are the S5 upper wall
band, which used the OpenArena `base_wall/concrete` texture and
read as uncolored beside the flat zone colors. The one-leaf BSP
(no PVS culling) makes the intrusion total, but depth rendering
is consistent on both guest sides, which is the evidence against
a renderer or guest bug. The thin diagonal lines are the
intended turret tracer beams (100 ms life, staggered), drawn at
half-width 2; they read as artifacts because they are thin.

## Fix

- Zone centers spaced 832 apart: (0,0), (832,832), (1664,1664),
  (2496,2496), (3328,3328). Room size and every zone-local
  spawn/think equation, count, allocation order, and gating rule
  are unchanged. Consecutive rooms now overlap only in a sealed
  64x64 corner.
- Rooms join through enclosed L corridors 256 wide around each
  turn point ((832,0), (832,1664), (2496,1664), (2496,3328)).
  Room perimeter walls are emitted on every edge, including the
  sealed overlap, except 256-wide doorway segments facing a
  corridor leg; doorways carry a trim header above z=224 in the
  entered zone's color, and the S5 portal posts/lintel stay.
  Corridor floors, walls, and ceilings are intentionally neutral
  gray, so the only next-zone geometry visible from a room is
  framed by its doorway.
- Upper walls are a 0.6x zone shade instead of concrete;
  pillars alternate trim/wall zone shades. No `base_wall`
  material remains in the generated map.
- Tracer beams widened in both cgams only: half-width 2.0 to
  3.5, modulate (255,200,80) to (255,220,120). Life, counts, and
  guest logic unchanged.
- The rail is tick-parameterized so checkpoint ticks and
  zone-entry timing survive the longer path: segment lengths
  1216/1664/1664/1664/1216 (total 7424), segment tick ranges
  [0,70]/[70,150]/[150,230]/[230,310]/[310,380], effective tick
  `te = t * railSpeed / 256.0f`, smoothstep yaw window widened
  to boundary +/-192. Formulas and operation order are pinned
  identically in both qagames in `spec.md`.
- `make-map.py` compacts the caulk document JSON after export;
  pretty-printed it crossed the repo's 1 MB committed-file limit
  at 316 brushes. The map text is unchanged by compaction.

Caulk regeneration is byte-identical across consecutive runs:
map md5 `c177d477be3bdd401e15e41e95062a00` (193,493 bytes),
caulk doc 564,689 bytes, 316 `add_box` brushes, only the five
expected `T0_UNKNOWN_ENTITY` findings for `info_stress_zone`.
`map2bsp.py` unmodified; BSP 855,516 bytes, one leaf.

## Parity

Four variants plus repeat, fixedtime harness, full OpenArena
assets: `STRESS VERIFY: pass`. Game and cgame checkpoint lines
identical across c-c, c-rust, rust-c, rust-rust, and the repeat;
all five checkpoint screenshots byte-identical across every run
(no capture-frame ledger entry this time); zero `vm-perf` lines
with the gate off.

| tick | zone | game hash | cgame entities/particles | cgame hash |
| --- | --- | --- | --- | --- |
| 70 | 1 grenades | 89ba5875 | 129 / 24 | e6f51e35 |
| 150 | 2 rockets | 8c8eb1ce | 80 / 48 | 0fdc3214 |
| 230 | 3 turrets | 7d355d47 | 40 / 2048 | 107a612c |
| 310 | 4 stress | 96ba98f1 | 247 / 0 | 56db257c |
| 380 | 4 stress | 86cb76cc | 247 / 2048 | ec35ad3d |

Module sizes (report-only): C qagame 23,460, C cgame 15,960;
Rust qagame 239,956, Rust cgame 140,792.

## Visual inspection

Checkpoint screenshots (ticks 70/150/230/310/380) and extracted
v3 recording frames at elapsed 0.8/2.0/6.0/10.8/14.0 s were
inspected. Every zone reads in its own color; transitions show
neutral gray corridor with the entered zone's portal trim framed
in the doorway; at elapsed 10.8 s both sides sit at turrets tick
276 with purple walls, the gray corridor doorway ahead, the
yellow portal post framed inside it, and tracer beams reading
as tracers. No next-zone pillars intrude, no beige concrete
remains. The tick-380 frame is a yellow particle wash, as in S5.

## Recording and perf

Re-recorded on the GCP host (Firefox/llvmpipe, no GPU) under the
S4/S5 overlay contract: start-synced, labeled, elapsed overlay,
thinking sparkline, per-zone median fps strip, no
time-normalizing. `stress-rail-side-by-side-v3.mp4`, 20.7 s,
3.5 MB, delivered with the PR, not committed. Finish (tick-380
checkpoint, relative to game init): C 18.74 s, Rust 18.70 s;
both sustain real time, no playtime divergence. Recording-run
zone median fps: C 200/143/29/200/62, Rust 125/111/26/125/59
(movers/grenades/rockets/turrets/stress). A first recording pair
was discarded because the two sides' HUD ticks sat ~20 ticks
apart at equal elapsed (browser-launch offset leaking into the
sync anchor); the shipped pair aligns within ~5 ticks.

Five interleaved primary pairs on the host, gate on: mean frame
work C 10.96 ms vs Rust 14.68 ms (1.34x), overall median 6 vs
9 ms, p95 40 vs 46 ms. Per-zone median frame work C/Rust:
movers 5/7 ms, grenades 7/9 ms, rockets 32/37 ms, turrets
5/8 ms, stress 16.5/19 ms. Rockets remain the slowest zone on
both sides at roughly 31/27 median fps on software GL; absolute
fps does not transfer to real GPUs, ratios and instruction
counts do. Checkpoint hashes in every host run match the parity
table above.

## Carried unverified items

Unchanged from S5: `stress_all_zones_think` implemented but not
exercised in-engine for later zones; dropped-event total only
inside the game hash; Python spec simulation not re-run against
later state; S2 parity-report anomaly unexplained; no real-GPU
confirmation of absolute frame cost. The HUD first letter is
still slightly cropped by the inherited composite crop.
