# idt3-e2e

End-to-end tests for games on this engine, with real input in a
real browser:

- **Demo scenarios** run on the debug build under manual stepping,
  record a demo around the play, and judge the demo.
- **Journeys** (`build="shipped"`) run the product build in real
  time on a fresh profile and judge only what a browser shows.
- **Goldens** compare screenshots with ones recorded from the C
  reference build.

## Install

    pip install -e path/to/idtech3-wasm/harness/e2e
    playwright install firefox
    idt3-e2e path/to/mygame [name ...]

It also needs `xvfb` when there is no display, and `cargo` to build
the demo decoder (or give a built one as `demo_dump`).

## A game

A directory:

    mygame/
      game.json
      scenarios/*.py
      goldens/          recorded pictures

`game.json` holds what the package cannot know.
`harness/e2e/games/openarena/game.json` is a complete one.

| Key | Holds |
|---|---|
| `name` | used in result folder names |
| `paths` | relative to the file. `engine`: an engine checkout, which supplies the builds and the demo decoder; or `debug`, `product`, `reference`, `demo_dump` one by one. `maps`, `out`, `scenarios`, `goldens` |
| `base_dir`, `packs`, `small_pack` | the pack directory, the names the page loads in order, the test pack |
| `startup`, `keys` | cvars for every scenario; movement keys |
| `events`, `items`, `numbers` | event code to name (`mask` strips repeat bits; `parm` names a list the parameter indexes); weapon, stat and state numbers |
| `ui` | virtual screen size, named points and regions, click `flows`, console lines |
| `hud` | status bar fields and digit images |
| `goldens` | sets of views: `kind` `world` or `menu`, each view's `steps` or `keys`, `tolerance`, `regions`, `masked` |

Any path can also be given on the command line (`--product DIR`).

## Scenarios

    from idt3e2e import scenario

    @scenario("jump", map="t_move")
    def jump(run):
        with run.player.recording() as take:
            run.player.hold("w", until=...)
        run.check("what was proved",
                  "jump" in run.game.names(take.timeline))

`map` names a baked map under `paths.maps`, or a stock map that one
of the game's `packs` already holds. On the debug build
`player.live()` also counts the WebGL calls made so far (`gl`) and
the pack reads (`io`).

`run.game` is the binding, `run.ui` its menus and status bar,
`run.player` the player. On the debug build `player.position()` and
`player.walk_to(x, y)` read the live probe: use them to steer only,
and take every verdict from `take.timeline`. A `shipped` scenario's
player has only the browser.

The player struct holds two events at a time, so
`Timeline.player_events()` also returns how many were lost between
snapshots.

A check that passes should have been seen to fail: break the
behaviour (or compare with a take that lacks it) and run it once.

## Sound

`audio.Recording.attach(player)` reloads a `shipped` page with a
tee on whatever it connects to the speakers. `load_sound` reads a
sound from the packs and `find` looks for it in the recording:
the score says how faithfully it played, the offset how long
after the latest mouse move. It needs an audio server the browser
can open (PulseAudio or PipeWire).

## Goldens

Both builds get the same console script and keys, and both pictures
are compared after the same JPEG encoding. `tolerance` is
the fraction of pixels that may differ; `regions` hold small parts
to a limit of their own; `masked` boxes are left out. A failed view
leaves the golden, actual and difference pictures.

    idt3-e2e mygame gallery                    # compare
    idt3-e2e mygame gallery --record-goldens   # from the reference
    idt3-e2e mygame gallery --update-goldens   # from the debug build

Prefer a reference build. `--update-goldens` accepts whatever the
build under test draws, bugs included: use it for a game with no
reference or for a change meant to look different, and look at
every changed picture. Commit new pictures only with the reason
they changed.

## Assumptions about the engine and game

The player and entity struct layouts, the demo format and the debug
page's hooks are the engine's. `timeline.py` also assumes Quake 3's
way of filling the two event slots and `externalEvent`, and `ui.py`
its virtual-screen scaling; a game that does either differently
needs those to move into its binding.
