# sandbox e2e

Shipped-build scenarios for the sandbox game, run by `idt3-e2e`
like the other games' journeys: real input, a fresh profile, and
verdicts from canvas pixels, the console and the network only.

    ./tools/build.sh --sandbox
    .venv/bin/idt3-e2e sandbox/e2e boot start-stop move look-jump hud sound \
        double-jump dodge crouch jump-pad teleporter \
        range-script button-relay door-blocked course course-hazard timer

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
- `double-jump`: a second press of Space in the air jumps again (the
  server's `air jump` line, a flight that rises about 75 units against
  46 for one jump), a third press and a held key do not.
- `dodge`: a double tap of A or W logs `dodge Left` or `dodge Forward`
  at 400 units a second; one tap, a held key and taps 560 ms apart do
  not.
- `crouch`: C logs `crouch` at x 353, where a standing player was
  stopped by the arch's face (368 less the body's 15); the crouched
  player walks under it, and `stand` is logged only past x 447.
- `jump-pad`: walking onto the yellow pad logs the solver's launch
  (up 515, across 124) and the flight lands on the 96-high ledge,
  origin at z 120.
- `teleporter`: the purple pad logs `teleport to -192 128 30`, the
  client logs `cue teleport`, and the pack's `sound/teleport.wav` is
  found in the samples sent to the speakers (needs the same audio
  server as `sound`). The file is scored block by block: the recording
  wanders in time by a millisecond or two while the game draws the new
  room, and one whole-file alignment scores a genuine copy 0.72.

- `range-script`: on the range, the touch pad runs the script's `press`
  sequence (`script: pressed`), the door starts to open, reaches the
  top, comes back after three seconds and reaches the floor; the
  doorway picture differs from the same viewpoint shut and open; the
  purple hazard pad sends the player back to the spawn.
- `button-relay`: the button's sequence uses a relay, and the door
  does not open until the relay's 250 ms wait has passed.
- `door-blocked`: a player standing in the doorway when the door
  comes back down is not crushed or pushed: `mover 70 blocked by 0`,
  and the door reaches the floor only once they step out. The place
  is read off the server's crouch and stand lines.
- `course`: the course from the start line to the loop by real key
  presses: double jump over the first pit, crouch under the arch, the
  button that calls the platform (stepped on at x 791, off at 1107
  across a 352-wide pit), the door's button, the pad onto the ledge,
  the finish, the teleporter and the start line again. No hazard may
  fire on the way.
- `course-hazard`: a single jump from the first pit's edge falls in
  and the script sends the player to the start; after checkpoint one
  the same fall sends them to the checkpoint.

- `timer`: three laps of the course by real keys (slow, quick, slow).
  The server logs one `timer stopped` a lap and starts a run only at a
  crossing of the line while the timer is idle; the HUD text is read
  back off the screenshots with the pack's own font atlas (`TIME` while
  running, `DONE` and `BEST` after, the best kept by a slower lap
  and replaced by a quicker one); nothing is drawn before a run and a
  new session starts with no timer. It needs `dist-sandbox/` built, for
  the font.

The course scenarios start the course with C at the menu (Enter
starts the range). Their timings are wall-clock frames of 16 ms, so
they are sensitive to a loaded machine: run them alone.

Every scenario keeps the server's lines in `moves.log` next to its
screenshots: one line for each jump, air jump, dodge, stance change,
pad, teleport and landing.

Record a video of a run with `--video DIR` (`idt3-e2e sandbox/e2e
move look-jump --video DIR`). `harness/e2e/record_videos.py` lists
only the OpenArena and push-cube games, so it does not cover this one.

`game.json` points `product` at `dist-sandbox/`, which has no
OpenArena packs and no links to any.
