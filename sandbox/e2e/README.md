# sandbox e2e

Shipped-build scenarios for the sandbox game, run by `idt3-e2e`
like the other games' journeys: real input, a fresh profile, and
verdicts from canvas pixels, the console and the network only.

    ./tools/build.sh --sandbox
    .venv/bin/idt3-e2e sandbox/e2e boot start-stop move look-jump hud sound

- `boot`: the menu draws, and the page fetched `sandbox/pak0.pk3`
  and nothing under `baseoa/`, `baseq3/` or `missionpack/`.
- `start-stop`: Enter starts a session on `range.bsp` (the canvas
  changes and is not blank), Escape returns to the menu, and a
  second start works from the same menu.
- `move`: W, S and D through the server change the view; the
  session stays up.
- `look-jump`: a click locks the pointer, real mouse strokes turn
  the view, Space lifts the camera and the player lands where the
  jump began.

- `hud`: the session draws a green crosshair at the middle of the
  canvas (the menu does not), the readout draws white text at the
  bottom left, and the readout changes when the player walks.
- `sound`: standing still plays neither movement cue; one hop plays
  `sound/jump.wav` and then `sound/land.wav`, found in the samples
  sent to the speakers with the framework's matched filter, and the
  client logs `cue jump` then `cue land`. It needs an audio server
  the browser can open (PulseAudio or PipeWire; a null sink is
  enough), or Firefox leaves its AudioContext suspended and the
  scenario fails at "the page plays audio".

Record a video of a run with `--video DIR` (`idt3-e2e sandbox/e2e
move look-jump --video DIR`). `harness/e2e/record_videos.py` lists
only the OpenArena and push-cube games, so it does not cover this one.

`game.json` points `product` at `dist-sandbox/`, which has no
OpenArena packs and no links to any.
