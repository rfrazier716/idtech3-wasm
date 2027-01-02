# Drawing the world

What does it take to put a room on the screen? We already loaded one
in chapter 2, and chapter 1 showed the range from the spawn. Yet the
client has not asked the renderer to draw anything in the sense the
renderer understands the word. Loading a map gives the renderer
something to draw *from*. Drawing is a separate act, and the client has
to repeat it every frame.

## The scene is rebuilt every frame

The renderer does not keep a list of what is in your world. It keeps a
*scene*: a pile of things submitted since the last clear. One frame of
the game is clear the scene, submit what should be seen, and render
it from a camera. Everything the player sees this frame is there
because the client submitted it this frame.

Here is our client's frame:

```rust
{{#include ../../client/src/lib.rs:session_frame}}
```

The last lines, after the scene is rendered, draw the crosshair and play
sounds. They belong to chapters 6 and 7, and we leave them alone here.

Read it in two halves. The first half builds a camera, and the last
three lines are the scene:

```rust
client.scene().clear();
client.scene().render(&view)?;
```

There are no `add_entity` calls between them, because the range has
nothing in it but the map. The world itself was loaded once at session
begin, and the renderer draws it from any camera we hand it. When
later chapters add things to look at (other players, a cube to push),
each goes between those two lines, every frame.

The trade-off is that we pay for a loop and the rebuilt state on each
frame, and what we buy is that the renderer can never hold a stale
copy. If the server stops saying something exists, it vanishes from the
next frame with no delete to forget, and a bug that skips a submit
shows up as an object missing for a frame rather than an object stuck
on the screen forever.

## A camera from a snapshot

Look at where the camera comes from. `ctx.snapshots().current()` is
the latest snapshot the host has received, and the only thing we read
from it is the player state: origin, view angles, view height, and the
area mask.

- **Origin and view height.** The server publishes where the player's
  *feet box* is. Eyes are higher. `VIEW_HEIGHT` is the offset from the
  origin to the eye, and we add it to the height before we build the
  camera. If the server leaves the word at zero we fall back to our
  shared constant.
- **View angles.** Three degrees: pitch, yaw, roll. `shared::angles_to_axis`
  turns them into the three unit vectors the renderer wants for the
  camera's orientation. We use our own function in `shared` (tested
  there, with the yaw-ninety-faces-plus-Y case) so both halves agree on
  what yaw means. Zero yaw looks down +X, as `angle 0` on a spawn does
  in chapter 2.
- **Field of view.** We ask for 90 degrees across and derive the
  vertical angle from the window's aspect ratio, so a wider window
  shows more sideways without stretching anything.
- **Area mask.** A bit string the server computes from where the
  player is, saying which areas of the map (the regions that
  doors can cut off from each other) are connected to the player. The
  renderer uses it to skip areas that cannot be seen. We copy it
  through untouched, into the fixed 32-byte array the view takes.
- **Time.** `frame.server_time_ms` goes in as the view's time, which is
  the time the renderer animates shaders by.

All of these are copied out of the borrowed snapshot into locals
before we take the next borrow, `client`. That is a Rust detail, not an
engine one: the snapshot view borrows the context it came from, and we
cannot use the client capabilities while it is alive.

## What the player sees

![Walking forward](images/sandbox-walk-forward.png)

*The range after holding W for about a second: the backstop's bullseye
panel is closer than in the spawn view of chapter 1.*

![The view turned with the mouse](images/sandbox-look-turned.png)

*After 400 pixels of mouse travel: the bullseye panel has swung to the
left edge, the yellow firing line runs across the floor, and the terrace
steps and the blue west wall fill the right.*

Both pictures are screenshots from the shipped build, taken by the
`move` and `look-jump` scenarios in `sandbox/e2e`. Neither is a render
the game drew locally: each is the camera the server's last snapshot
implied.

## What is still missing

We draw the room and nothing in it. There are no other players to add
to the scene, and nothing on the screen but the scene (chapter 6 adds a
HUD on top of it). More importantly, the camera is only as fresh as
the last snapshot. Chapter 5 makes the player move and looks at what
that freshness feels like.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/902b52785f8ef2c6da9e42741b16ee4dc51f30f5/sandbox).
