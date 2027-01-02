# Sound

You press Space and the view rises and falls. Did the game notice? A
picture tells you what the server decided, but a jump in a shooter is
also a *sound*: a small effort noise as you leave the floor and a thud
as you meet it. Without them the movement we built in chapter 5 looks
right and feels like a demo. So how does a game from 1999 make a sound,
and where in our client does the decision to make one live?

## How the engine plays a sound

The engine mixes sound itself. The host gives it an audio output; the
engine fills it, a few milliseconds at a time, with whatever sounds are
playing. Our code never touches samples. It does two things:

1. **Register** a sound by name. `register_sound(b"sound/jump.wav")`
   finds the file in the packs, loads it, and answers a handle. As with
   shaders, registering the same name twice gives the same handle, and a
   handle is an index into the engine's table, not a file.
2. **Start** it by handle. `start_sound` plays it at a place in the world
   or attached to an entity, so that it gets quieter and pans with
   distance. `start_local_sound` plays it on a *channel* and nowhere in
   particular, as if it were in your head. A sound of your own doing
   (your jump) belongs to the listener, not the world, so we use the
   local one.

The channel is a label the sound is filed under. Stock has a short
fixed list of them (automatic, local, weapon, voice, item, body, local
sound, announcer), and what a game does with the label is up to the game.
We use 6, the one stock calls `CHAN_LOCAL_SOUND`, for sounds that belong
to the listener.

## The sounds come from the pack builder

No binary asset is committed to this repository, and that includes
sounds. `build_pak.py` synthesizes the ones we need when it builds the
pack:

```python
{{#include ../../tools/build_pak.py:movement_cues}}
```

Each is a sine wave that sweeps from one pitch to another and fades out
exponentially, a few tenths of a second long, with a little deterministic
noise on the landing so it thuds rather than hums. They are
placeholders: they are there to prove the path from the game to the
speakers, and a sound designer would replace them without touching any
code, because the client knows only the names. The pack builder already
made the game's other cues (a shot, a hit, a door); those are not played
by anything yet. The teleport cue is played, by [Jump pads and teleporters](ch09-jump-pads-and-teleporters.md), and for a
different reason than these two: the server marks a teleport in the
player state instead of leaving the client to infer it.

The pack is built twice to the same bytes, as it was before, so the new
files do not make the build differ from run to run.

## Where the decision comes from

In stock Quake 3 the server does it. The movement code, running on the
server and on the client for prediction, *adds an event* to the player
state when a jump starts or a fall ends (`EV_JUMP`, `EV_FALL_SHORT`
and friends), and the client's event code turns each into a sound. The
sound is a consequence of an event the server published, so every
client hears the same thing.

Our server publishes no events. It publishes where the player is, how
fast, and what they stand on, and those three are enough to work out the
same two moments:

- the player was on the ground and now is not, *and* they are moving up:
  that is a jump;
- the player was in the air and now is on the ground: that is a landing.

"Moving up" is what separates a jump from walking off a ledge, where the
player also leaves the ground but with no upward speed. The detector is
a small struct that remembers the last snapshot's answer:

```rust
{{#include ../../client/src/cues.rs:feet}}
```

There are two numbers in it. A jump needs an upward speed over 100; a
jump leaves the floor at 270. A landing needs a downward speed over
100 just before impact, and here is the reason for the odd field, `fall`.
The snapshot that first shows the player back on the ground has their
vertical speed already zeroed by the floor, so the speed of the *impact*
is the one from the last snapshot in the air. We keep it.

The 100 is not a guess. Stock's `PM_CrashLand` squares the speed at
impact, multiplies by 0.0001, and returns without making any sound if the
result is below 1, which is a speed of 100. We used the same cutoff, so
stepping down a stair does not thud and a real drop does.

The function is pure: two numbers in, maybe a cue out, no host. That is
why its tests run natively without an engine:

```rust
{{#include ../../client/src/cues.rs:cue}}
```

The tests cover a jump followed by a landing, the same snapshot seen on
two frames (the client runs once per rendered frame, many times per
snapshot, so it has to produce one cue, not one per frame), walking off
a ledge, a short step down, and a session that begins in the air.

## Playing it

The frame asks the detector and plays what it answers:

```rust
{{#include ../../client/src/lib.rs:cue_detect}}
```

```rust
{{#include ../../client/src/lib.rs:play_cue}}
```

`play_cue` also prints a line to the console, `sandbox client: cue jump`
or `sandbox client: cue land`. That is not decoration: it is how a test
sees that the game *decided* to play the sound, separately from whether
the speakers got it, and how you can see it too: the lines are in the browser's developer
console.

![The view just after the jump cue](images/sandbox-jump-cue.png)

*A frame taken by the `sound` scenario just after Space was released. The
player is in the air (`AIR`, and a height of 68 where the spawn is 24),
and the console line at the top left is the cue the client logged for
this jump. The readout's speed is zero: the player is not walking, only
rising.*

The trade-off is that the cue is derived from the snapshot, so it arrives
with the snapshot and not with the key, the same delay as the picture in
chapter 5. The two agree with each other, which is the point: the sound
and the camera both follow the server's decision. One consequence of
inferring from snapshots is that we can only see what changed *between*
them. A hop that began and ended inside one snapshot interval would play
nothing. The shortest jump the player can make takes about half a second
and a snapshot is 50 milliseconds, so it cannot happen here.

## Can a test hear it?

It can, with some effort, and the effort is worth describing because it
is the only way to know the sound reached the speaker and not just the
function. The end-to-end framework injects a small script into the page
that copies whatever the page sends to the audio output into a recorder.
The test then searches the recording for the pack's own `jump.wav` with a
*matched filter*: it slides the known sound along the recording and
scores how well each position matches, from 0 (nothing alike) to 1 (an
exact copy at any volume).

The `sound` scenario does three things on the shipped build:

1. stands still for a second and a half and searches for both sounds. It
   finds neither (scores 0.00). Without this control, a high score below
   would not mean much;
2. hops once. It finds `jump.wav` (score 0.95) and then `land.wav`
   (0.91), the landing 570 to 710 ms after the jump in the two runs we
   made, with the jump itself 90 to 140 ms after the key;
3. checks that the client logged exactly `cue jump` then `cue land`.

It needs a working audio output. A browser starts an audio context
suspended until the page has had a click, and Firefox will not start one
at all if the machine has no audio server. On the machine this chapter
was written on, with none installed, the context stayed suspended after
any number of clicks and keys, and the scenario failed at "the page plays
audio" with nothing recorded. It passed after installing PulseAudio, which
makes a null output; no sound is audible, but the page's context runs and
the recorder has samples. Any machine running the scenario needs the same.

## What it sounds like

Run the game as in chapter 1, click the canvas to start (a click is the
gesture the browser needs to start audio; Enter alone is not enough
for it), and tap Space. You should hear a short rising chirp, and about
half a second later a low thump.

## What is still missing

- **Other players and the world.** Everything here is a local sound. The
  engine can play a sound at a position, attached to an entity and
  moving with it, and we do not use it yet: nothing in the range makes a
  sound at a place.
- **Footsteps, and a quieter landing for a shorter fall.** The stock
  game has separate sounds by fall distance. We have one landing.
- **Cues for the air jump and the dodge.** Both leave the floor or
  change speed in ways the two-number detector was not written for: the
  dodge plays the jump cue, because it lifts the player off the floor
  fast enough, and a jump in the air plays nothing, because there is no
  floor to leave.
- **Prediction.** When the client moves the player before the server
  answers, a cue that waits for the snapshot will be late. The detector
  is a function of two numbers, so it can be fed whatever state the
  client decides to trust, but the client has no prediction to feed it
  (see [chapter 12](ch12-the-course-timer.md)).
- **Listening.** The test matches the sound against the speaker feed; a
  person has not been asked whether it sounds good.

What the player can now do is see, and hear, and walk. The range still
does nothing back. The chapters that follow give it something to do:
doors, pads and a teleporter.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/b844c3ccc92b37ddf0117d53db962ea2a514d996/sandbox).
