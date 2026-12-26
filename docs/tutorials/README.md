# Tutorials

Hands-on lectures for building games on this engine, written to be read in
order. They assume you know the fundamentals (C, some systems programming, a
little linear algebra) and explain the rest as they go.

## The series

1. [Building a game on the Quake 3 engine: the trap interface](01-trap-interface.md)
   — The architecture in one idea: an engine that renders, mixes sound, moves
   packets, and collides boxes, plus three sandboxed modules (game, cgame, ui)
   that tell it what game to be, talking through a fixed table of numbered
   traps. What each trap family lets you build, where the line between game
   code and engine work falls, and how to extend the interface without
   breaking existing mods.
2. [Pushing a cube: a complete tiny game](02-push-cube.md) — A small game
   built end to end on the ideas from tutorial 1, so you can see the trap
   interface in your fingers rather than just in your head.

3. [Writing a game module in Rust](03-rust-game-module.md) — The same
   trap interface from the Rust side: a `no_std` crate against generated
   bindings and shared types, one-command pk3 builds, the entity
   manifest map editors read, determinism rules, and the measured costs
   ledger. C authors get the generated header package from the same
   trap table.

## How these docs work

These tutorials are plain Markdown, kept in the repo next to the code they
describe, and they render as-is on GitHub. That is deliberate: the docs
version with the engine, diffs review like code, and there is no build step
between writing a sentence and reading it. If the series outgrows a folder of
files, a docs site (mdBook, Read the Docs, or similar) can layer on top of the
same Markdown later without rewriting anything.

The Rust API itself is documented separately with `cargo doc`, generated from
the doc comments in the source. These tutorials cover the concepts and the
shape of the system; `cargo doc` is the reference for exact signatures.

## Commenting while you read

`reader.html` in this directory is a single self-contained page with every
tutorial inlined. Open it in any browser straight from disk (`file://`
works; no server, no account, works offline). It is built around the
quote-then-question pattern: read, find a line you want to ask about, ask.

- **Select any passage** with the mouse and a "comment on selection" button
  appears. Click it and type your question; the quoted text is kept with it.
- Or click the **comment** button under any section heading to ask about
  the section as a whole.
- Everything saves automatically to the browser's local storage as you
  type, so it survives closing the tab. Quoted passages collect in a panel
  at the top where you can edit or delete them.

When you are done, **Export comments (.md)** downloads
`tutorial-comments.md`, or **Copy comments** puts the same text on the
clipboard. The export is quote-then-question pairs in document order,
grouped by tutorial, ready to paste to Muse:

```markdown
# Tutorial comments

Exported 2026-12-22 from docs/tutorials/reader.html

## 01-trap-interface.md

> Floats cross the trap boundary bit-cast through integers.
> — The trap interface (#the-trap-interface)

Explain this part?
```

Comments live only in that browser's local storage, so export before
switching machines. After editing a tutorial, regenerate the reader with
`python3 build-reader.py`; the Markdown stays the source of truth.
Screenshots referenced by the tutorials live in `../images/` and are
inlined into `reader.html` as data URIs by the build script, so the
reader stays a single offline file, images included.
