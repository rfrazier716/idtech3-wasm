# The HUD

What tells a player where they are aiming, or that they are moving at
all? Chapter 5 gave us a player who walks, and a picture of the room
sliding past. There is nothing on the screen that is not the room.
A first-person game needs a few marks that belong to the *player* and
not the *world*: a crosshair at the middle, and some numbers. We call
the lot the HUD, the heads-up display, and in this chapter we add a
crosshair and a readout of the player's speed, position and footing.

The course timer goes here as well, at the top right, but not yet: there
is no timer to show until there is a course, and [chapter
12](ch12-the-course-timer.md) adds both. We do not draw one now.

## Two kinds of drawing

The scene from chapter 4 is three-dimensional: we give the renderer a
camera and it projects the world onto the screen. The HUD is
two-dimensional. It is a set of pictures stretched over rectangles of
the screen, in pixels, drawn after the scene has been rendered so that
they land on top of it. The engine exposes this as `Draw2d`: you give it
a shader (a registered picture), a rectangle, the part of the picture
to use (texture coordinates), and it draws. The color you last set tints
everything that follows, until you set it again.

Our menu already does this, by hand, and it is worth looking at what
hand-drawing costs. The menu's `draw_text` loops over the bytes of a
string, turns each into a cell of the font picture (the font atlas is
sixteen by sixteen cells, and a byte's value is its cell), scales the
640x480 coordinates it was written in to the real display size, and
calls `draw_pic` once per character. That is fine for one title and one
prompt. A HUD has more to say, in more places, and on displays of any
shape, so we would rather not write that loop a second time.

## The ui crate

The repository has a crate for the job, `ui`, and it is an *SDK* crate.
That word has a specific meaning here: it owns nothing and it runs only
when our game calls it. The engine does not know it exists, and a game
that wants to draw its own way (the push-cube example draws one title
picture) never names it. What it gives us is:

- a **canvas**: a virtual screen whose size we choose, mapped onto the
  real display. We work in 640x480 and the crate scales to whatever the
  window is;
- **text**: a font is anything that can answer "what does byte `n` look
  like", and `GridFont` is the answer for a fixed-cell atlas like ours.
  Text has a scale, a color, a drop shadow and an alignment;
- **anchors**, which say where the virtual screen sits when the window
  is wider than it is tall.

It also has widgets (buttons, lists, text fields) that we do not use
yet. It refuses to decide what goes on a HUD: that is the game's.

The client now depends on it, and the repository's guardrails list the
edge, so adding a dependency to a game is a visible change.

## The HUD, in one function

Here is the whole of it:

```rust
{{#include ../../client/src/lib.rs:draw_hud}}
```

A `Canvas` is built over the game's `Draw2d` for one frame. Its
arguments are the virtual size, an anchor, and a "white" shader, a
plain white picture that rectangles are drawn with (ours is the one the
menu already registers).

**The crosshair.** The picture is 32 by 32, so we put a 32 by 32
rectangle with its top-left at (304, 224), which centers it in a 640 by
480 screen. The anchor for this call is `Center`: the virtual screen
keeps its shape and sits in the middle of the display, so the crosshair
stays square and at the middle whatever the window's aspect. The picture
itself comes from the pack, like everything else: `crosshair_tga` in
`build_pak.py` draws a green cross with a gap at the middle and a dark
outline, and the client registers it by name as `gfx/2d/crosshair`.
The outline is half transparent, and the 2D shader blends by alpha, so
the cross reads against a dark wall and a bright one.

**The readout.** We switch the anchor to `Left`, which pins the virtual
screen to the left edge of a wide display instead of centering it, and
draw three lines of text at scale 2: the speed, the position, and
whether the server says the player is on the ground. Each line is an
ordinary `format!` of a number, and `draw_text` does the per-character
loop we would otherwise write. The shadow is a black copy drawn one
unit down and right underneath, which is what keeps white text legible
on a pale wall.

We put the readout at the bottom left and not the top left for a reason
we found by looking. The engine prints console lines (the connection
messages, and our own log lines) at the top left of the screen for a few
seconds, and a readout drawn there is overprinted by them. Those lines
are the host's, so we moved out of their way.

### Speed

"Speed" here is horizontal speed: the length of the velocity with the
vertical part left out, in world units per second. It is what a player
means by "how fast am I going", and it does not spike when they jump.
It is a shared function, so any part of the game, including a test, can
compute it the same way:

```rust
{{#include ../../shared/src/lib.rs:horizontal_speed}}
```

The square root comes from the movement SDK's `sqrt`, which is correctly
rounded and gives the same bits on every target. Our crates are `no_std`,
where the usual `f32::sqrt` is not available, so we borrow the routine
the walking code already uses. The test `speed_ignores_the_vertical_part`
in that file checks the arithmetic.

### Where the numbers come from

Look at how `draw_hud` is called, at the end of the frame from chapter 4:

```rust
client.scene().clear();
client.scene().render(&view)?;
self.draw_hud(client, origin, velocity, grounded);
```

The origin, the velocity and the ground state are read out of the
snapshot at the top of `session_frame`, in the same place as the camera's
origin and angles. Two of them are words in the player state we already
had a name for (`ORIGIN`, `VELOCITY`), and "grounded" is the ground
entity word the server already published: anything other than "no
entity" means the player is standing on something.

So the HUD is a window on the server's state in exactly the way the
camera is. Chapter 5's lesson applies to it unchanged: the speed you
read is the speed at the last snapshot, a tick or so behind your hands.
We have not corrected for that.

## What it looks like

Run it. Build and serve as in chapter 1, press Enter, and hold W.

![The HUD in the range](images/sandbox-hud.png)

*The range after walking forward for about a second. The green cross is
the crosshair; the three lines at the bottom left are the readout. Speed
is 319 units per second (the walking tuning in `walk.rs` is 320), the
position is where the server put the player, and the player is on the
ground. The
three lines of white text at the top are the host's console output, the
reason the readout is at the bottom.*

The earlier chapters' pictures were taken before this chapter's code
existed, so they show the room without the crosshair and the readout.
Run the game now and you will see them on all of those views.

The `hud` scenario in `sandbox/e2e` is what checks this on the shipped
build, from the canvas pixels: that the middle of the screen has the
crosshair's green (and the menu's does not), that the bottom-left corner
has white text, that the text changes when the player walks, and that the
crosshair is still at the middle when the player is moving. It looks at
pixels rather than reading the text back: it shows that the readout's
region changes when the player moves, not that it says "319".

## What is still missing

- **The timer.** The course and its timer come at the end of the phase.
- **A reading of the readout's text.** Nothing checks the words of this
  readout, only that the region of the screen changes. A bug that
  printed the wrong number would pass. (The timer's lines, in chapter 12,
  are read back off the screen.)
- **Widescreen.** We chose the anchors for a wide display and the `ui`
  crate documents the mapping, but we have only looked at the HUD in an
  800 by 600 window.
- **Typed input.** The crate has a text field, and we do not use it. A
  text field needs the typed characters, and the host does not yet send
  them to a native game: it routes text input to chat only
  ([issue #241](https://github.com/rfrazier716/idtech3-wasm/issues/241)).
  The HUD only draws, so it does not need them, but a name entry or a
  console of our own would.
- **The menu.** It still draws its text with the hand-written loop. It
  could use the same canvas.

The game looks right now, and it is quiet. The next chapter gives the
player a jump you can hear.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/b844c3ccc92b37ddf0117d53db962ea2a514d996/sandbox).
