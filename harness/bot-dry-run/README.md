# Bot dry run (M3.8)

Host-linked acceptance for the botlib adapter: the Rust
server host over the real game QVM, real botlib through
`engine/code/server/sv_bot_rust.c`, one bot (angelyss,
skill 4) on aggressor, 1200 frames at 50 ms. Asserts the
bot connects, stays active, thinks (botlib traps and
usercmds flow), and moves more than 100 units.

This crate is test-only. It sits outside the rust
workspace and the product build; `build.rs` compiles
botlib, the adapter, `q_shared.c`, `q_math.c`, and
`stubs.c` (the smallest honest Com_/FS_/Z_/Hunk_/Cvar_
surface: FS over one extracted pack directory, zone and
hunk over malloc, a tiny cvar table, `Com_Error` aborts).
The Rust side implements `Engine` with fake services and
real botlib, and the `idt3_rs_sv_bot_*` world callbacks
over dispatch's `BotWorld`.

Run, from the repo root:

```sh
mkdir -p /tmp/bot-fs
python3 -c "import zipfile; zipfile.ZipFile('dist/baseoa/harness.pk3').extractall('/tmp/bot-fs')"
IDT3_BOT_FS_ROOT=/tmp/bot-fs \
  cargo run --manifest-path harness/bot-dry-run/Cargo.toml
```

Assets are never committed; absent pack or AAS skips
cleanly with the blocker named.

Recorded discrepancy: the AAS header's recorded BSP
checksum (-412133527 for aggressor) does not match the
CM lump checksum computed over the harness BSP
(675546089, verified against C `Com_BlockChecksum`), yet
the product loads this pair. The dry run presents the
recorded value so botlib validates and loads as in the
product; explaining the spawn checksum path is M3.10's.
