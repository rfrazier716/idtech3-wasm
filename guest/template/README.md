# Template game module

Copy this crate to start a Rust game module. It answers the game
export commands, prints through the trap boundary, seeds its RNG
from `GAME_INIT`, and declares its map entities in `entities.json`
so map editors know the classnames instead of flagging them unknown.

One command builds and packages it, from the repo root:

```sh
python3 tools/build-guest.py --kind game --crate guest/template \
    --manifest guest/template/entities.json \
    --out build/template/pak0.pk3
```

The pk3 contains `vm/qagame.qvm` and `entities.json`. Tutorial 03
(`docs/tutorials/03-rust-game-module.md`) walks through growing this
into a real game; `guest/pushcube-game` is the finished shape at
small scale. The guest check builds this template, validates the
manifest (including a negative test), and drives the module
natively, so the starting point cannot silently rot.
