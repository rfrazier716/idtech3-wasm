# AGENTS.md (sandbox)

Rules for agents working in `sandbox/`: the native game and the
mdBook guide written alongside it. The repo-wide rules in the root
`AGENTS.md` apply here too. This file adds what is specific to the
game and the book.

## The game

- The game crates (`shared`, `server`, `client`, `app`) depend on
  `contracts` and `sandbox-shared` only (`app` also on `engine`),
  plus SDK crates once a chapter needs one. Server and client never
  name each other; what both must agree on lives in `shared`.
- Nothing here uses OpenArena content, classnames or QVM code, and
  no binary asset is committed. The pack is baked at build time from
  text sources by `tools/build_pak.py`.
- The game must stay deletable both ways: remove `sandbox/` and the
  engine and OpenArena still build and pass; build with
  `tools/build.sh --sandbox` and the tree has no `idt3-qvm` and
  `tools/check-legacy-symbols.py` is clean.
- Only `rust/host-web/src/composition.rs` knows the game exists,
  behind the optional `sandbox` feature. The push-cube example is
  frozen; do not edit it.
- Browser tests live in `sandbox/e2e/` and run on the shipped build.
  A player-visible bug gets a scenario that fails first. Never loosen
  a check to get green, never recreate OpenArena goldens.

## The book

The book is `sandbox/guide/` (mdBook). The rules below are from
campaign #226, which is the copy of record if they drift.

### Reader

Knows Rust and understands system architecture at a high level. Does
not know idTech 3 or game development. Skip Rust basics; explain game
ideas (ticks, snapshots, traces, prediction) where they first appear.

### Voice

The guide is written in Ryan's voice. His posts are the reference;
read two or three before drafting a chapter:
<https://github.com/rfrazier716/rfrazier716.github.io/tree/main/posts>

- Informative and technical, with lots of examples.
- "We" build; "you" are the reader.
- Open a chapter with a problem or a question.
- Announce the code, show it, then explain it, including the
  tradeoff.
- State how the engine works, give the reason or history, then say
  what it means for the reader's code. Behavior is not a "weird
  quirk": this is a game engine from 1999, ported to Rust.
- Humor is occasional and mild. No bits such as "I hate to be the
  bearer of bad news".
- Link generously, caption every figure, and end by saying what is
  still missing and leads into what comes next.

An approved sample:

> This is a game engine from 1999, ported to Rust without SDL,
> Emscripten or any of the original C, and its renderer works the way
> the original did. It doesn't keep a list of objects in your world.
> Every frame we clear the scene, submit everything we want to see,
> and render it from the camera's point of view:
>
> ```rust
> scene.clear();
> scene.add_entity(&player);
> scene.render(&view)?;
> ```
>
> If you've used a modern engine, you might expect to create the
> player once and have it stay on screen until you delete it. Here,
> leaving out `add_entity` for one frame means the player isn't drawn
> that frame. The benefit is that the renderer can never hold a stale
> copy of your game: what you see is exactly what the client
> submitted.

### Code references

- Snippets shown on a page come from the source through mdBook
  `include`, never pasted by hand. Mark the region in the source with
  `ANCHOR: name` / `ANCHOR_END: name` comments and include it with
  `{{#include path:name}}`.
- "See the full file" links are pinned to a commit hash. Commit the
  code first, then the chapter that links to it.
- Merge guide PRs with a merge commit. Squash and rebase merges
  rewrite the hashes.

### Truth

- A chapter claims only what the running code does. Run what the
  chapter tells the reader to run before committing it. If the code
  does not do something yet, the chapter says it does not, under
  "what is still missing". No invented APIs, tools, or distribution
  mechanisms.
- Figures are screenshots taken from the shipped build, saved under
  `docs/images/` (the one place the asset guard allows pictures),
  with a caption.
- Like the rest of the repo, the book states current truth: no
  status, progress or task lists. Work is tracked in issues.

### Building the book

    mdbook build sandbox/guide

mdBook is not in this repo; install it with `cargo install mdbook`.
