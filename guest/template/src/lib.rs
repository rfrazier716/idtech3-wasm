//! Template game module in Rust: copy this crate to start a game.
//!
//! This is the smallest honest game module. It answers the engine's
//! game export commands, prints through the trap boundary, keeps its
//! state in the runtime state cell, seeds its RNG from `GAME_INIT`
//! (the only entropy a deterministic guest may use), and declares
//! its map entities in `entities.json` beside this crate so map
//! editors know the classnames instead of flagging them unknown.
//! The classname constants below mirror that manifest; the guest
//! check asserts they agree.
//!
//! Build and package it with one command from the repo root:
//!
//! ```sh
//! python3 tools/build-guest.py --kind game --crate guest/template \
//!     --manifest guest/template/entities.json \
//!     --out build/template/pak0.pk3
//! ```
//!
//! What a real game adds next, in the order tutorial 03 walks
//! through: entity and client arrays published with
//! `trap_LocateGameData`, spawning from the entity string, client
//! connect and think, and movement from the shared `qvm-movement`
//! crate. `guest/pushcube-game` is that finished shape at small
//! scale; this template is where you start reading.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;
use qvm_runtime::Rng;

#[path = "../../../harness/checks/qvm-traps/generated/game_traps.rs"]
mod traps;

// The allocator arena lives in BSS; 256 KiB is generous for a
// template. Raise it as entity arrays grow (pushcube uses 768 KiB).
qvm_runtime::arena_allocator!(256 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Game);

// gameExport_t (g_public.h). The generated bindings own trap
// numbers; export numbers are hand-defined here, as in the other
// guests, until the generator owns them too.
const GAME_INIT: i32 = 0;
const GAME_SHUTDOWN: i32 = 1;
const GAME_CLIENT_CONNECT: i32 = 2;
const GAME_CLIENT_BEGIN: i32 = 3;
const GAME_CLIENT_USERINFO_CHANGED: i32 = 4;
const GAME_CLIENT_DISCONNECT: i32 = 5;
const GAME_CLIENT_COMMAND: i32 = 6;
const GAME_CLIENT_THINK: i32 = 7;
const GAME_RUN_FRAME: i32 = 8;
const GAME_CONSOLE_COMMAND: i32 = 9;
const BOTAI_START_FRAME: i32 = 10;

/// Classnames this module implements. Mirror of entities.json;
/// keep the two in agreement (the guest check enforces it).
pub const ENTITY_CLASSNAMES: &[&str] =
    &["func_template_mover", "info_template_spawn"];

struct Game {
    rng: Rng,
    level_time: i32,
    frames: i32,
}

impl Game {
    fn new() -> Self {
        Game { rng: Rng::new(0), level_time: 0, frames: 0 }
    }

    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            GAME_INIT => {
                // args: levelTime, randomSeed, restart. The seed is
                // the guest's only entropy source; same seed and
                // same commands must give the same transcript.
                self.level_time = args[1];
                self.rng = Rng::new(args[2]);
                self.frames = 0;
                print("template: game initialized\n");
                0
            }
            GAME_SHUTDOWN => {
                print("template: shutdown\n");
                0
            }
            GAME_RUN_FRAME => {
                self.level_time = args[1];
                self.frames += 1;
                self.frames
            }
            // Client lifecycle and console commands are accepted
            // and ignored until the game grows rules for them.
            // Returning 0 declines a console command politely.
            GAME_CLIENT_CONNECT
            | GAME_CLIENT_BEGIN
            | GAME_CLIENT_USERINFO_CHANGED
            | GAME_CLIENT_DISCONNECT
            | GAME_CLIENT_COMMAND
            | GAME_CLIENT_THINK
            | GAME_CONSOLE_COMMAND
            | BOTAI_START_FRAME => 0,
            command => {
                let mut line =
                    String::from("template: unknown vmMain command ");
                push_i32(&mut line, command);
                line.push('\n');
                print(&line);
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| { slot.write(Game::new()); },
        |game: &mut Game, args| game.handle(args),
        // A nested activation cannot see state; decline it. Real
        // guests answer the nested commands they must (see
        // guest/README.md on re-entrancy).
        |_| -1,
    )
});

fn print(text: &str) {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

/// Integer formatting without core::fmt. Formatting floats through
/// core::fmt works but costs module size; see tutorial 03.
fn push_i32(out: &mut String, value: i32) {
    let mut buf = [0u8; 12];
    let mut n = (value as i64).unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}
