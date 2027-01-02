# Advanced movement

Chapter 5 ended with a player who walks, turns and jumps once. Three
more moves are what a fast shooter is made of: a second jump in the air,
a crouch, and a quick sideways hop on a double tap. None of them needs
anything new from the engine. They are rules about the same commands the
client already sends, so they live where the walk lives, in the shared
crate, and the server runs them authoritatively on the one routine.

That last point decides the design. A move is *not* a client event the
server is told about. The client sends only its keys as axis bytes and a
time, as before, and every rule below is a function of those commands.
The server keeps the memory a rule needs between commands in the
player's `Mover`, so nothing is remembered anywhere a second caller
could not reach.

## What the player remembers

```rust
{{#include ../../shared/src/walk.rs:mover}}
```

`Extra` is the new part. It holds the count of jumps taken in the air,
whether the jump key was already down, the stance, when each direction
key was last pressed, and when the next dodge is allowed. `Moves` is what
one command *did*; the server turns it into a console line, and the
end-to-end tests read those lines as evidence.

The numbers are one block of named constants:

```rust
{{#include ../../shared/src/walk.rs:advanced_tuning}}
```

## The rules

These are this game's rules, not the stock game's. Each one is pinned by
a unit test in `walk.rs`, named after the sentence below.

**Double jump.**

- A press of Space on the floor is the jump of chapter 5.
- A *new* press (the key was up in the previous command) while in the air
  jumps once more, at most `MAX_AIR_JUMPS` (1) times until the feet next
  touch a walkable floor. A third press in the same flight does nothing.
- Holding the key is not a press. The test `holding_the_key_is_not_a_second_press`
  is the reason a player who holds Space through a hop does not also
  get the second jump.
- The air jump sets the upward speed to *at least* 230 units a second.
  Taking the maximum means it cannot make a rising player slower: a
  player thrown up fast by a pad keeps that speed.
- A single jump from the floor rises about 46 units (270 squared over
  twice the gravity of 800). The `double-jump` scenario, pressing again
  just after leaving the floor, rises about 75 in all.

**Crouch.** Crouch is the `+movedown` axis, which the client binds to
`C` (see `BINDINGS` in the client, where one more word was added to the
string of bindings). The command's up axis is negative while it is
held, so the stance is also a function of the commands alone.

```rust
{{#include ../../shared/src/walk.rs:stance}}
```

- Crouching shrinks the hull from the top, to 16 units above the origin
  instead of 32, and lowers the eye to 12. The body's existing box is
  the server's and the client's one hull; nothing in the contract had to
  learn a second one, the routine passes the current mins and maxs to the
  trace it is given.
- Crouching always works. *Standing* needs room: the routine traces the
  tall hull where the player is, and a player under an arch stays
  crouched until they are clear of it, however long the key is up.
- A crouched player on the floor walks at a quarter of the walking speed.
- Crouching *in the air* is the crouch jump. The head stays where it was
  and the feet come up by 16 units, which lets a player clear an edge
  that a standing player's feet would catch, if there is room for the
  lifted box. Standing up in the air puts the origin back, so pressing
  crouch and stand repeatedly in the air gains nothing, and a test says
  so.

**Dodge.**

```rust
{{#include ../../shared/src/walk.rs:dodge_detect}}
```

- A *press* is a direction key that was up in the previous command and
  is down in this one. Two presses of the same direction within 300 ms
  are a dodge. A single tap, a held key and two taps 560 ms apart are
  not, and each is a test.
- Time comes from the command's own clock, not from the frame the
  player's machine drew, so a slow frame cannot turn a double tap into
  two slow ones and a fast server cannot see one tap as two.
- A dodge replaces the horizontal velocity with 400 units a second along
  the tapped direction (relative to the view's yaw) and lifts the player
  at 200 units a second: a hop of about 25 units. It needs the floor and
  a standing body, and the next is not available for 800 ms.

## Where the rules sit

```rust
{{#include ../../shared/src/walk.rs:step}}
```

They sit in the same place chapter 5 put the jump, between finding the
ground and turning the axes into a wish direction, because all of them
change velocity before the SDK's primitives run. One thing is worth
seeing in the code: a press is a fact about the *command*, not about
each 16 ms slice of it, so it is read once before the loop and acted on
in the command's first slice. Otherwise a 50 ms command, cut into four
slices, could jump four times.

The server needed little: it runs `step`, turns `Moves` into console
lines, and publishes the eye height (and the smaller hull, on the
player's entity) so the view drops when crouched. The client needed one
binding.

![The view at the top of a double jump](images/sandbox-double-jump-air.png)

*The player at the top of a double jump: the HUD reads AIR and the
height is 79, where a single jump's peak is about 46. The log lines at
the top are the client's cues: the jump, the landing of the first, and
the jump again. The air jump makes no cue of its own.*

![A dodge to the left, in the air](images/sandbox-dodge.png)

*A double tap of A: a sideways hop. The readout shows the speed the
dodge set.*

![The crouch arch](images/sandbox-crouch-arch.png)

*The arch in the range. A standing player is stopped at its face; the
crouched one walks under it, and stands up only once clear.*

## Honest limits

- **Nothing here is predicted.** The client does not run this routine to
  move the view ahead of the server. It draws what the server
  publishes. The rules are in shared code so that a later chapter can
  run them on the client; that is a claim about where they live, not
  about what the player feels today.
- **The sounds are the old two.** The dodge lifts the player off the
  floor fast enough that the jump cue plays; the air jump plays nothing.
- **No wall jumps, no ramp jumps, no dodge in the air.** The dodge needs
  the floor.
- **The numbers are a first guess.** They were chosen to look right, not
  tuned by anyone who has played long with them.

The end-to-end scenarios `double-jump`, `dodge` and `crouch` press real
keys in a real browser and read the server's lines: the jump's rise, the
air jump's 230 units a second, the dodge's 400, and the place the crouch
begins and ends. The arch is placed so that a build without crouching
cannot pass it.

[See the full files at this commit](https://github.com/rfrazier716/idtech3-wasm/tree/28544cb78913997cae0db891802aed00acaad805/sandbox).
