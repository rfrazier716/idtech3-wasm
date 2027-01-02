# Client and server: who owns what

Where does the player live? It is a fair question once the player can
move, because there are two programs that could answer it. The client
is the one the human is sitting in front of, with the keyboard, the
screen and the lowest possible delay between a key press and a
picture. The server is the one that knows the map's collision, every
other player, and which of them is allowed to be where. If both keep a
position for the player, one of them is wrong some of the time, and the
rest of a multiplayer game is deciding which one.

idTech 3 settled that in 1999 and the answer has not changed: **the
server owns the game**. The client never says "I am at (100, 0, 24)".
It says what the player's hands are doing, and the server works out
what follows. This chapter is about where that line falls in our code,
what crosses it in each direction, and what the split costs.

## Two crates that cannot see each other

The game is three crates and a glue crate:

| Crate | Job |
|---|---|
| `sandbox-server` | The game module the engine runs as the authority. |
| `sandbox-client` | The game module that draws, and reads the player's input. |
| `sandbox-shared` | What both must agree on: the map name, the wire-word layout, and (from this chapter on) the walking routine. |
| `sandbox-app` | The composition: a name and two constructors. |

The server and client crates depend on `contracts` (the engine's
interface types) and on `sandbox-shared`, and on nothing else of ours.
Neither can name the other. That is enforced, not a habit: the
guardrail called `game sides` fails if a server crate depends on a
client crate or the reverse.

The reason is that whatever two halves can reach in each other they
will eventually use, and then the server has a hidden dependency on a
renderer. With the rule in place the only way to share something is to
put it in `shared` where a reader of either side will find it, and the
only way to talk is through the engine.

## What each side owns

| | Server | Client |
|---|---|---|
| The player's position and velocity | Owns it. | Reads it from a snapshot. |
| The map's collision | Asks the host to trace. | Does not trace (yet). |
| Keys, mouse, bindings | Never sees them. | Owns them. |
| The camera | No idea one exists. | Builds it every frame. |
| The scene the renderer draws | Not involved. | Submits it every frame. |
| What happens when two commands disagree | Decides. | Does what it is told. |

The things that cross are few, and they are the contract of this
game, not of the engine in general:

- **Client to server: the usercmd.** A small record the host builds
  every frame from the keyboard and mouse: a time, three view angles,
  three axis bytes (forward, right, up, each -127 to 127), and a
  button mask. It carries intent, not state. There is no position in
  it for the server to believe.
- **Server to client: the snapshot.** A periodic picture of the world
  as the server sees it: the entities other clients should draw, and
  the *player state* for the receiving client, which is the record
  the camera is built from.

The host sits in between and does the unglamorous work: it turns
presses into usercmds, sends them, and delivers snapshots. Neither
game half runs the network.

## What the server keeps

One `Player` per seat, and inside it, the whole of the movement state:

```rust
{{#include ../../server/src/lib.rs:player}}
```

`Mover` is defined in the shared crate and the next two chapters take
it apart. What matters here is where it lives: in the server's own
array, indexed by seat. Nothing outside the server holds a reference
to it. When the host says a seat has a new command, the server reads
it and advances that one `Mover`:

```rust
{{#include ../../server/src/lib.rs:think}}
```

`client_think` is called once for each usercmd the host records for a
seat. `ctx.net().usercmd(seat)` is the command, and
`ctx.world().trace` is the host's collision query for the loaded map.
We pass the trace in as a closure, with the player's own entity number
as the entity to ignore, so a sweep of the player's box does not stop
on the player. The server's contribution to walking is that sentence
and nothing else: choose the command, supply the trace, call
`walk::step` (next chapters).

The server then *publishes* the result, which is the only way the
client learns anything: it writes the entity other clients draw, and
the player state the owner draws from. The fields we set are the ones
the camera needs: origin, velocity, view angles, view height, and the
`delta_angles` that chapter 5 explains. The word indices for those
fields live in `shared`, because the client has to read the same slots
the server wrote.

## What the client keeps

The client keeps the menu, and for a session, nothing about the
player's position at all. It has what it needs in the last snapshot
and throws it away next frame. Its jobs in a session are three:

1. Turn the keys into commands. That is mostly the host's work; the
   game's part is the bindings and one scale factor (chapter 5).
2. Load the map for the renderer (chapter 2 showed this).
3. Draw, every frame, from the latest snapshot (chapter 4).

The client also decides nothing about the world. It does not know
whether a wall is where it looks like a wall is; it only knows where
the server said the player was.

## What this costs

The design is simple to reason about and it has a price, and we should
say the price now because the next chapters pay it.

Pressing W on the client does nothing on the client. The key becomes a
usercmd; the usercmd crosses to the server; the server moves the
player on its next step; the result leaves in a snapshot; the client
draws *that*. The picture on your screen is always the server's answer
to a question you asked a moment ago.

On a loopback, as in this book's setup where the page runs both
halves, that moment is short, but it is not zero, and on a real network
it is the round-trip time. Chapter 5 shows where the steps in that loop
sit in our code, and what they do to the feel of the game. The fix is
called prediction: the client runs the same movement itself, on its
own copy of the state, and corrects it when the server disagrees. It
needs the client to be able to ask the map questions. The engine now
offers that (`ClientCtx::collision()`, [issue
#245](https://github.com/rfrazier716/idtech3-wasm/issues/245)), and this
game's client does not use it: this guide has no prediction chapter. The
slot for it is marked in the table of contents and [chapter
12](ch12-the-course-timer.md) says what is missing. Nothing in this
chapter pretends to it.

## What is still missing

The split exists and one thing crosses each way, but the client only
draws the room. Next we look at how: the scene the client submits each
frame, and the camera built from the player state.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/902b52785f8ef2c6da9e42741b16ee4dc51f30f5/sandbox).
