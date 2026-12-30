# End-to-end framework

Drives the game in a real browser with real input, in three ways:

- **Demo scenarios** run on the debug build under manual stepping,
  record a demo around the play, and judge the demo.
- **Journeys** (`build="shipped"`) run the product build in real
  time on a fresh profile and judge only what a browser shows:
  canvas pixels, the console, page errors, pointer lock.
- **Goldens** compare screenshots with ones recorded from the C
  reference build.

Run them with `harness/e2e/run.py <game> [name ...]`; `AGENTS.md`,
"End-to-end tests", has the setup. `--map-dir` points at baked maps
kept elsewhere. Results land in
`harness/out/e2e-framework/<game>-<name>/`.

## Core and plugin

`framework/` knows the engine only: the player and entity struct
fields on the wire, demo files, input, pictures and the runner. It
never imports a game. A plugin in `games/<name>/` exposes `GAME`
(`framework.plugin.Game`) and owns what the numbers mean (event
codes, stat slots, items), where things are on screen, and its
maps, scenarios and goldens.

## Scenarios

    @GAME.scenario("jump", map="t_move")
    def jump(run):
        with run.player.recording() as take:
            run.player.hold("forward", until=...)
        run.check("what was proved", ok, "detail")

`until`, `player.position()` and `player.walk_to(x, y)` read the
live probe. Use them to steer only; take every verdict from
`take.timeline`. Input is always real key and mouse events, so a
broken input path fails the scenario.

The player struct holds two events at a time, so
`Timeline.player_events()` also returns how many were lost
between snapshots.

A check that passes should have been seen to fail: break the
behaviour (or compare with a take that lacks it) and run it once.

## Journeys

    @GAME.scenario("boot", build="shipped")
    def boot(run):
        ...

`run.page` is a `browser.BrowserPage`. There is no probe.

## Goldens

A `Goldens` is a set of `View`s of a map (`kind="world"`) or of
menus (`kind="menu"`). Both engines get the same console script and
keys. A view's `tolerance` is the fraction of pixels that may
differ; `regions` hold small parts, such as the status bar, to a
limit of their own. A failed view leaves the golden, actual and
difference pictures.

    run.py openarena gallery --record-goldens   # from the reference
    run.py openarena gallery                    # compare

Commit re-recorded pictures only with the reason they changed.
Never record them from the build under test.
