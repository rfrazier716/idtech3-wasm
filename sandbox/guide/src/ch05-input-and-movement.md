# Input and movement

What happens between pressing W and the room sliding past? The answer
crosses the client, the host, the server, a shared routine and the
client again, and we have to write the parts that belong to the game
and leave the rest alone. By the end of this chapter the player walks,
strafes, jumps and looks around on the range, and we will have felt
something we do not like. The fix is prediction, and this guide does
not have it: see "What is still missing" below.

## Keys become commands

A keyboard has no meaning to the engine until a key is *bound*. The
host knows a set of movement commands (`+forward`, `+back`, `+moveleft`,
`+moveright`, `+moveup`) that mean "this axis is pushed while the key is
held". A game that ships a `default.cfg` gets its bindings from that.
Ours ships none, so the client sets them itself at startup:

```rust
{{#include ../../client/src/lib.rs:bindings}}
```

The bindings are ordinary console commands, so the client queues them
the way it queued `map range` in chapter 2. The host executes them on
its next command pass. The Space bar is bound to `+moveup` and we use
it to jump: the up axis being above zero is the jump request, the
engine defines the plumbing and the game gives it a meaning.

Every frame the host looks at what is held and builds a *usercmd*: the
time, the three view angles as 16-bit shorts, forward/right/up axis
bytes (127 for a held key), and the buttons. The mouse goes in through
the angles: each frame's mouse travel is added to the view angles the
host keeps, and the sum is what the usercmd carries.

There is one line in the game that is easy to miss and that we missed
the first time. The host multiplies mouse travel by a factor the game
sets, and it resets that factor to zero every time a session begins.
A game that never sets it has a mouse that moves and a view that does
not:

```rust
{{#include ../../client/src/lib.rs:mouse_scale}}
```

Stock cgame uses the factor for zoom: a zoomed-in player turns slower.
We have no zoom, so we say 1.0 once, at session begin. The end-to-end
scenario `look-jump` is what caught it, by moving a real mouse and
finding the picture unchanged.

## Why the server sets the angles at spawn

The angles in a usercmd are not the direction the player faces. They
are what the *client's input has accumulated*, and a client that has
spent five minutes in a menu, or in another match, carries whatever
total it carries. The direction the player faces is the command's angles
plus an offset that lives on the server side, `delta_angles`. The host
adds them for us (`update_view_angles` in the movement crate does the
sum, wrapping it on the 16-bit circle, and clamps pitch to just under
straight up and down).

At spawn the server wants the player to face the map's `angle`, so on
the first command it sets `delta_angles` to whatever makes that
command's angles come out as the spawn yaw. The first command also
starts the player's clock: the server has no reason to run movement
for the time before the player existed. That is `Mover::begin`, and
the only other thing it does is reset the view. After it, the player
turns by turning the mouse, and the offset stays put.

## The shared routine

Now the movement itself. The engine's movement SDK (`rust/movement`)
is a crate of small, separate pieces: slicing a command's time span,
applying friction, accelerating, sliding a box through the world with a
step-up, and finding the ground. It does not know what a game is. It
does not decide how high you jump, how fast you run, or what
buttons mean. Every piece takes plain data and a *trace*, a closure
that answers "if this box moved from here to there, where does it hit
something?", and gives back plain data.

The game decides how to arrange the pieces, and that arrangement is
`walk::step` in `sandbox-shared`. The shared crate is the right place
because whoever moves a player must move them the same way. Today only
the server calls it. First the numbers:

```rust
{{#include ../../shared/src/walk.rs:tuning}}
```

They are the stock values. 320 units a second of top speed, 800 of
gravity, a jump launch at 270, and a pitch limit just short of
vertical. Using the stock numbers puts the range on a scale the
original game's players would recognise. Then the state:

```rust
{{#include ../../shared/src/walk.rs:mover}}
```

A `Mover` is a body (origin, velocity, a box), the ground state, the time
it has been advanced to, the angle offset, and the last view. It is
plain data the caller owns: the server keeps one per seat, and nothing in
it refers to a client or a server. Finally the step:

```rust
{{#include ../../shared/src/walk.rs:step}}
```

One command's time span is cut into slices of at most 16 ms, and each
slice goes through the same sequence:

1. Update the view angles from the command.
2. Find the ground, by tracing a short way down.
3. Choose the stance ([Advanced movement](ch08-advanced-movement.md): crouching), then jump if the up axis
   is pressed and the player stands on something: set the vertical
   velocity, and mark the body as in the air. The included code also
   jumps once more in the air and dodges; both are that chapter's, and
   both sit in this same place for the same reason.
4. Turn the forward and right axes into a wish direction along the
   view's yaw, and scale them so a diagonal is not faster.
5. Apply friction (on the ground only), then accelerate towards the
   wish direction, with a stronger pull on the ground than in the air.
6. Slide through the world with gravity, stepping up small ledges.
7. Find the ground again, so the next slice, and the snapshot, know.

Slicing matters. A player on a slow frame sends a long command, and
moving them in one big step would tunnel them through a thin wall, and
give different friction than a fast frame. Sixteen milliseconds is the
largest step we take; the routine also caps how much time one command
can make up, so a client that claims a minute passed gets one second.

Two design decisions are worth saying out loud. First, jumping is in
our routine, not the SDK: changing the velocity before the primitives
run is three lines of game policy, and a game with no jump or a
double-jump changes only those lines. The [Advanced movement](ch08-advanced-movement.md) chapter does exactly that. Second, the SDK takes a trace
closure and returns what the trace returns if it fails. The server
passes the host's world query; the tests pass a function that describes
a floor. The routine has no idea which it got.

## The server runs it

That is the whole of the server's movement, which chapter 3 showed:
`advance` starts the player on their first command and calls
`walk::step`:

```rust
{{#include ../../server/src/lib.rs:advance}}
```

The unit tests pin this path. `the_server_moves_a_player_with_the_shared_routine`
runs the server's `advance` over a series of commands on a floor and
runs `walk::step` directly over the same commands on a fresh `Mover`,
and asserts the two land on the same origin and velocity to the bit. If
someone adds a second copy of the movement rules to the server (a
tempting shortcut for a one-off behavior), that test is where the copy
shows up. The walking tests in `walk.rs` cover the behavior itself: that
forward accelerates along the view yaw, that the jump peaks near 45.6
units, that the player lands again, that a failing trace comes back as an
error and that a minute-long gap is capped.

## What it feels like

Run it. Build and serve `dist-sandbox/` as in chapter 1, press Enter,
and use WASD, Space and the mouse.

![The view after jumping](images/sandbox-jump-air.png)

*The view a moment after pressing Space: the same turned view as the last
chapter's, seen from higher up.*

It works. It also does not feel like it is attached to your hands, and
the reason is the architecture we just built. Nothing on the client
moves the camera. A press travels to the server, the server moves the
player on the command it is handed, and the camera moves when the next
snapshot arrives with the new origin. Three things add up to the delay:

- the client sends commands in packets, not the instant a key goes
  down (its default is up to 30 a second),
- the server does its work in fixed steps (its default `sv_fps` is 20, a
  tick every 50 ms) and sends snapshots at the rate the client asked
  for (`snaps 20`, the host's default userinfo),
- the client draws the player state from the latest snapshot as it
  arrived: we do not interpolate the player's own view between
  snapshots.

So the camera, and the turn of your view, is updated in steps at the
snapshot rate, later than the key by a command packet plus up to a
snapshot interval. On the loopback the browser runs both halves on, the
network contributes nothing; the tick and the snapshot interval do.
We have not measured the delay in milliseconds, and the scenarios do not
assert one. They assert what the server did, from the picture: that
forward, back and strafing change the view, that the mouse turns it,
that Space lifts the camera, and that the player lands where the jump
began.

What you are seeing is a shipped design's honest behavior: the server is
authoritative, the client is a window on it, and a window on something
that lives 50 ms away has the delay of 50 ms. Over a real network the
delay is worse, and the correction is not to make the server faster.

## What is still missing

Prediction. The client should run `walk::step` itself, on a copy of the
`Mover`, the moment a key goes down, and draw that, then quietly correct
it when the server's answer differs. The routine is already written for
it: it is in `shared`, it takes a trace rather than a world, and it
owns no client or server state. What it lacked while we wrote this phase was a trace the client can
call: the client had no way to ask the map a collision question, and
we were not going to fake one with a floor. The engine has since gained
one ([issue #245](https://github.com/rfrazier716/idtech3-wasm/issues/245):
`ClientCtx::collision()`), and this game's client does not call it. Wiring
it to `walk::step`, and what that does to the feel of the game, is the
prediction chapter, and it is not written. So every chapter after this
one is for a client that draws only what the server last said. The delay
you just felt is in the game all the way to the last page.

Before that there is a range to walk through and a lot of it does
nothing yet: the doors, the touch pad, the button and the hazard are
placed and not listened to until [Jump pads and
teleporters](ch09-jump-pads-and-teleporters.md) and the two chapters
after it give those classnames a meaning.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/902b52785f8ef2c6da9e42741b16ee4dc51f30f5/sandbox).
