# push-cube e2e

Scenarios for the native proof game (SDK campaign #127, slice S4
#203): `boot`, `push`, and `shell-session-shell`, against the
shipped build, judged by the screen and the console like the
OpenArena journeys.

The shipped build for this game is the push-cube variant:
`tools/build.sh --push-cube` builds the same page and host into
`dist-pushcube/`, composed with the native game instead of QVM
OpenArena and legacy QVM support off (S5, #213), with its map
pack under `dist-pushcube/pushcube/` and
the OpenArena base packs linked from `dist/` (fetch them first
with `tools/fetch-assets.sh`). `game.json` points `product` at
that directory.

    ./tools/build.sh --push-cube
    idt3-e2e harness/e2e/games/push-cube boot push shell-session-shell
