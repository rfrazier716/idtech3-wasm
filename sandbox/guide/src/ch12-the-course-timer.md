# The course timer

How long did that take? It is the question a course exists to ask, and the
obvious answer, a stopwatch in the client, is the wrong one. The client
draws what it is told. If it also decides when a run starts and stops, then
the person with the fastest time is the person who edited the client. So
the clock has to live where the rules live, on the server, and the client
has to be able to show it without ever measuring anything itself.

By the end of this chapter the course is timed: crossing the start line
starts a clock, standing on the ledge stops it, the top right corner of the
screen shows the time and the best one this session, and the teleporter
that sends you back to the start bay lets you go again.

## Who decides when

The course already knows where its start and finish are: chapter 10's
script runs `start_run` when a player enters the start volume and
`finish_run` on the ledge, and chapter 11 built the course around them.
A timer is two more steps in those two sequences:

```json
{{#include ../../maps/course/course.script.json:9:14}}
    ...
{{#include ../../maps/course/course.script.json:23:27}}
```

`timer_start` and `timer_stop` are two more actions in the vocabulary the
game registers with the scripting layer, next to `announce` and `send_to`.
Like `send_to`, they act on whoever set the script off, the *activator*,
because the clock belongs to a player and not to the map:

```rust
{{#include ../../server/src/script.rs:timer_actions}}
```

An action does not touch the clock itself. The script runs in the part of
the server that knows about the map, so the action only pushes an
`Outcome` for the seat; the server's frame, which owns the players, applies
it. This is the same split as `announce` and `mover_use` in chapter 10:
the script says what happened and the game decides what it costs.

```rust
{{#include ../../server/src/lib.rs:apply_timer}}
```

The clock itself is a small type with no idea where it lives:

```rust
{{#include ../../server/src/timer.rs:timer}}
```

Two of its choices are rules of this game. Starting a run while one is
running is ignored, so running back over the start line does not reset the
clock; the script's `run` register says the same thing a second way
(`start_run` aborts unless the run is not in progress), and the two agree
because the register is what lets the teleporter loop restart the course
once it has finished. And the best time is a field of `Timer`, in the
server's memory: it lasts as long as the server keeps the player. Leave
the session with Escape and the next session is a new server with a new
`Timer`. Nothing is written anywhere, so there is no file, no cookie and no
leaderboard. If you want one, the place to put it is the
`Finish` that `stop` returns.

Times are server *level time* in milliseconds, and level time advances in
server frames, 50 ms at the default 20 a second. A run is a whole number of
frames long, which is why the times in this chapter end in 0 or 50.

## Publishing the clock

The player state that rides in every snapshot has sixteen `stats` words.
Stock Quake 3 keeps health and ammunition in them; this game has neither,
so the server publishes the timer there and the client reads it back. The
constants live in `sandbox-shared`, the crate both sides depend on:

```rust
{{#include ../../shared/src/lib.rs:timer_words}}
```

That `split` and `join` are there because of the obvious way to publish a
time, which is one word, and which does not work. The `stats` words cross
the wire as signed 16-bit shorts, the way stock sends health and
ammunition. We tried one word per time first. It worked for the first two
runs of a session and not for the third: the server's level time had passed
32 seconds, the start time no longer fitted in a short, and it arrived
negative. The HUD showed a clock a minute fast while the server's own log,
which never went through the wire, said the run took seventeen seconds. The
scenario below reads the HUD back off the screen, which is the only reason
that was noticed: a unit test of the server's arithmetic passes, and so does
a test of the client's formatting. What was wrong was the crossing between
them.

The lesson is about the contract, not the timer: a word of player state is
*what the wire can carry*, not what `i32` can hold, and a value that
depends on how long the server has been up is exactly the kind that works
in every short test. The server now sends each time as two words of 15
bits, and the client joins them again. It is good for twelve days of server
time. The server's part is four lines in the frame that publishes the
player:

```rust
{{#include ../../server/src/lib.rs:publish_timer}}
```

## Drawing it

The client measures nothing. While a run is going it draws *the snapshot's
server time less the start the server published*; when the run is over it
draws the time the server published; the best is the best the server
published. The whole of the client's logic is one function, and it is pure
so it can be tested without a renderer:

```rust
{{#include ../../client/src/timer.rs:timer_lines}}
```

```rust
{{#include ../../client/src/timer.rs:format_time}}
```

The frame reads the words, joins the pairs and asks for the lines:

```rust
{{#include ../../client/src/lib.rs:read_timer}}
```

and draws them in the top right corner, right-aligned, clear of the
console's notify lines that the engine prints at the top left (the reason
the speed readout of chapter 6 is at the bottom):

```rust
{{#include ../../client/src/lib.rs:draw_timer}}
```

Because it is the snapshot's time that counts, and snapshots come every
50 ms, the running clock moves in 50 ms steps and is never ahead of the
server. Before the first run begins nothing is drawn, and a running clock
with no best shows `BEST --`.

![The clock running, the best of an earlier run beneath it](images/sandbox-timer-running.png)

*Mid-way across the second pit, on the platform, during the second run of
a session. `TIME` is the server's clock, running; `BEST` is the first
run's 16.05 seconds, which it beat at the end of this run.*

![The run finished](images/sandbox-timer-finished.png)

*On the ledge after the third run. The clock stopped at 17.75 seconds,
the server's `timer stopped, 17750 ms` line, and the best stays the second
run's 13.10: a slower run does not replace it.*

## Try it

Build and serve as in chapter 1. At the menu press **C**. Nothing is drawn
in the corner until you cross the start line, the yellow one a few steps
ahead. Then the clock runs. Get to the ledge (a jump and a jump in the air,
a crouch, the button for the platform, the door's button, the pad) and it
stops and shows `DONE` and `BEST`. Walk into the purple teleporter at the
end of the ledge and you are back in the start bay, and crossing the line
again starts the next run; the best you set is still there. Press Escape
and start again and it is gone.

One thing will surprise you once. The teleporter puts you back *moving
forward*, so you cross the line and start a run before you have decided to.
That is the script doing what it says: it is not a separate "reset" step,
and it is the reason the script guards `start_run` with the register. If
you would rather walk back to the bay, a run started by the loop simply
keeps running until you finish it.

## The test

The `timer` scenario plays three laps of the course by real key presses on
the shipped build, each a full run of chapter 11's course: one slow (it
waits on the far end of the platform), one quick, and one slow again. It
asserts that:

- before any run, the top right corner has no text and the server has
  logged no timer line;
- each lap, the server logs `timer stopped` once, and a `timer started`
  only when the player crosses the line while the timer is idle (two in the
  first lap, counting the one the loop begins; one in the second; none in
  the third);
- the HUD, *read back off the screenshot*, counts while the run is on, shows
  the server's time when it stops, and shows the session best;
- the first run sets the best, the quicker second replaces it, and the
  slower third keeps it.

The reading is the part that has teeth. The scenario cuts each letter out
of the pack's own font atlas, the file the game draws with, and matches every
cell of the top right corner against it; a clock that shows 1:09 when the
server says 0:05 fails the check, as the one-word timer did. A
test that checked only that "the corner changed" would have passed it.

```sh
.venv/bin/idt3-e2e sandbox/e2e timer
```

## What is still missing

- **Prediction.** The whole phase is built without it, and it is the
  biggest thing that is not here. This game's client asks the map no collision
  question, so it does not move the player, or carry them along a platform,
  before the server's snapshot arrives, and everything in this book from
  chapter 5 on has the delay that chapter describes. The engine now gives
  a native client that question ([issue
  #245](https://github.com/rfrazier716/idtech3-wasm/issues/245), the
  `collision()` capability on the client context), and this game does not
  use it. The prediction chapter belongs after this one, and the table of
  contents holds its place. Until it is written this guide says nothing
  about how prediction behaves in this game, because the game does not
  do it.
- **Persistence.** The best is session-only by design. There is nowhere
  to put it yet.
- **More than one player.** The timer is per seat and the code does not
  treat seat 0 specially, but no scenario has a second player on the course.
- **Sound and a message.** The finish is a number on the screen. There
  is no cue for starting or finishing and no message; `announce` still goes
  to the console.
- **Fractions of a frame.** A time is a whole number of 50 ms frames. A
  finer clock would need the server to interpolate between frames, and a
  game that ranks runs by a few milliseconds would want to.

## Where this leaves us

We started with an empty directory. We now have a game of four crates and
a pack baked from text, two maps, a server that owns the rules, a client
that draws what it is told and plays the sounds it infers, a scripting
layer that the map ships with its own logic, movers that carry a player
across a pit, and a timed obstacle course that you can play from a static
web server with no other game's files. Every chapter's code is the code in
the repository, and every claim in it has a scenario that plays it on the
shipped build.

What this guide does not yet have is a client that can move the player on
its own, and the phase is incomplete without it. The next chapter in this
book is that one.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/4a03c586/sandbox).
