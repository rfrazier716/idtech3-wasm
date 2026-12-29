# End-to-end framework

Plays a scenario on the debug build with real keyboard input,
records a demo around it, and judges the demo.

    ./tools/build.sh --debug
    python3 harness/e2e/maps/build_maps.py t_move
    .venv/bin/python harness/e2e/run.py openarena jump

`run.py <game> [scenario ...]`; `--map-dir` points at baked maps
kept elsewhere. Demos, console log and results land in
`harness/out/e2e-framework/<game>-<scenario>/`.

## Core and plugin

`framework/` knows the engine only: the player and entity struct
fields on the wire, demo files, input and the runner. It never
imports a game. A plugin in `games/<name>/` exposes `GAME`
(`framework.Game`) and owns what the numbers mean: event codes,
stat slots, items, maps and scenarios.

## Scenarios

    @GAME.scenario("jump", map="t_move")
    def jump(run):
        with run.player.recording() as take:
            run.player.hold("w", until=...)
        run.check("what was proved", ok, "detail")

`until` and `player.position()` read the live probe. Use them to
steer only; take every verdict from `take.timeline`.

The player struct holds two events at a time, so
`Timeline.player_events()` also returns how many were lost
between snapshots.
