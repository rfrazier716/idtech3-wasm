# target range

The hull/hitbox split in a playable SDK game (S3 of #116): scripted
dummies that lean and turn, with head, chest, arm, pelvis, and leg hit
boxes; a crate with no hit boxes; two hitscan weapons (rifle, piercing
rail) over the engine's sorted hit list. Movement stops on hulls and the
crate and passes through hit boxes; shots hit boxes and the crate and
pass through hulls.

The game and cgame are linked into the binary (`rust/range-game`,
`rust/range-cgame`, shared derivation in `rust/range-shared`), and
registered by the push-cube app under its `range` feature.

## Build and run

```sh
python3 examples/target-range/map/make-map.py   # regenerate range.map (committed)
python3 examples/target-range/build-assets.py   # build/range/pak0.pk3, map only
IDT3_SDK_APP=range ./tools/build-host-web.sh    # dist-host/ with the range app
```

Serve `dist-host/` with OpenArena packs in `baseoa/` and the overlay at
`range/pak0.pk3`, open `raw.html?exec=map+range`. Client commands:
`weapon rifle|rail`, `range_beat N` (stand at capture beat N).

## Capture

`capture.py` records the five exit-gate beats with Playwright's video
recorder in Firefox under Xvfb (the harness browser stack) and writes
the video, per-beat screenshots, and the console log under
`harness/out/range-capture/`. `--route-only` boots, walks, and records
without the beats.

## Tests and frame cost

```sh
cd rust
cargo test -p idt3-pushcube-app --test range           # scenarios over a real server
cargo test --release -p idt3-pushcube-app --test range_frame_cost \
    -- --ignored --nocapture --test-threads=1          # 16 and 64 dummies, host numbers
```

Set `RANGE_BSP=examples/target-range/build/range/staging/maps/range.bsp`
(absolute path) to run them against the map's walls instead of a
brushless world.
