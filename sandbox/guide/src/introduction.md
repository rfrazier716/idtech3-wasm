# Introduction

This is a game engine from 1999, ported to Rust without SDL,
Emscripten or any of the original C, and it runs in a browser. The
question this book answers is a practical one: what does it take to
build a game of your own on it, from an empty directory to a game you can play in the page?

We answer it by building a real game in `sandbox/`, one phase at a
time. Phase 1 aims at a single-map obstacle course; later phases add
multiplayer. Every chapter ends with
something you can build and run, and the code on the page is the code
in the repository: snippets are included from the source, never
pasted, so if the source changes the page changes with it.

## Who this is for

You know Rust and you understand system architecture at a high level:
processes, a client and a server, messages between them. You do not
need to know idTech 3 or have written a game. When a game idea shows up
for the first time (a tick, a snapshot, a trace, prediction) we stop
and explain it.

## What you need

- This repository, checked out, with the toolchain that
  `./tools/setup.sh` installs.
- `python3`, `node`, and a browser. Our tests run in Firefox.
- `q3map2`, the map compiler. It is not part of this repository;
  [the first chapter](ch01-setup-and-first-room.md) says where the
  build looks for it.
- `mdbook`, to build this book (`cargo install mdbook`).

## The shape of the game

The game is four crates in `sandbox/`:

| Crate | Job |
|---|---|
| `sandbox-shared` | what the server and client must agree on |
| `sandbox-server` | the authority: decides where things are |
| `sandbox-client` | menus and drawing: decides what you see |
| `sandbox-app` | wires the other three into the engine |

The server and client never name each other. Anything both need goes in
`sandbox-shared`, and the repository's source guardrails check the dependency
direction.

Nothing here uses OpenArena assets or the legacy QVM game modules the
engine can also run. The game brings its own pack, and the build that
produces it fetches no other game's files.
