//! Server frame cost of the target range at 16 and 64 dummies
//! (S3 exit gate: "host numbers, labeled as such").
//!
//! Measures the game's `RunFrame` over the real server: every
//! dummy's boxes derived from state and time, written into its
//! body, and relinked (copy, bounds union, sector filing), plus
//! one player's `ClientThink` (movement against hulls) and, once
//! the fire path is filled, one rail shot per frame through
//! `trace_hits` and the multi-hit policy. Snapshot building and
//! networking are not in it: they are unchanged by hit boxes
//! (snapshots carry state words only).
//!
//! Run on the host, release, single thread:
//!
//! ```sh
//! cd rust
//! cargo test --release -p idt3-pushcube-app --test range_frame_cost \
//!     -- --ignored --nocapture --test-threads=1
//! # against the real walls:
//! RANGE_BSP=../examples/target-range/build/range/staging/maps/range.bsp cargo test ...
//! ```
//!
//! Prints one line per configuration: mean, p50, p99 microseconds
//! per server frame, labeled with the host (`uname -m`, CPU model
//! from /proc/cpuinfo). Ignored by default: timings are not
//! assertions.
mod common;

use std::time::Instant;

use abi::UserCmd;
use common::ServerHost;
use game_api::{GameCall, GameModule, Seat};
use range_game::RangeGame;
use range_shared::{DummyScript, Weapon};

const START: i32 = 1000;
const FRAME_MS: i32 = 50;
const WARMUP: i32 = 200;
const FRAMES: i32 = 2000;

fn host_label() -> String {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split(':').nth(1))
                .map(|m| m.trim().to_string())
        })
        .unwrap_or_else(|| "unknown cpu".to_string());
    format!(
        "host: native {} {}, {} build",
        std::env::consts::ARCH,
        cpu,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    )
}

/// `count` dummies on a 64-unit grid centered in the room (inside
/// the range map), each with its own lean and turn.
fn range_with(count: usize) -> (RangeGame, ServerHost, Seat) {
    let mut host = ServerHost::new();
    host.set_entities(&[&[
        ("classname", "info_player_deathmatch"),
        ("origin", "-448 0 24"),
    ]]);
    let mut game = RangeGame::new();
    game.dispatch(
        &mut host,
        GameCall::Init {
            level_time_ms: START,
            random_seed: 1,
            restart: false,
        },
    )
    .unwrap();
    let side = (count as f32).sqrt().ceil() as usize;
    for k in 0..count {
        let (gx, gy) = ((k % side) as f32, (k / side) as f32);
        game.spawn_dummy(
            &mut host,
            [
                64.0 * gx - 32.0 * side as f32,
                64.0 * gy - 32.0 * side as f32,
                24.0,
            ],
            DummyScript {
                start_ms: START + 37 * k as i32,
                lean_period_ms: 1500 + 250 * (k % 5) as i32,
                lean_amplitude_deg: 35.0,
                base_yaw_deg: 15.0 * k as f32,
                turn_rate_deg_s: 30.0 - 10.0 * (k % 7) as f32,
            },
        )
        .unwrap();
    }
    let seat = Seat::new(0);
    game.dispatch(
        &mut host,
        GameCall::ClientConnect {
            seat,
            first_time: true,
            is_bot: false,
        },
    )
    .unwrap();
    game.dispatch(&mut host, GameCall::ClientBegin { seat })
        .unwrap();
    (game, host, seat)
}

/// One server frame: the player's command, then `RunFrame`,
/// then (with `shots`) one rail shot across the grid.
fn frame(game: &mut RangeGame, host: &mut ServerHost, seat: Seat, t: i32, shots: bool) {
    host.cmds.entry(seat.get()).or_default().push_back(UserCmd {
        server_time: t,
        right: if (t / 1000) % 2 == 0 { 64 } else { -64 },
        ..UserCmd::default()
    });
    game.dispatch(host, GameCall::ClientThink { seat }).unwrap();
    game.dispatch(host, GameCall::RunFrame { level_time_ms: t })
        .unwrap();
    if shots {
        let y = ((t / FRAME_MS) % 64) as f32 * 8.0 - 256.0;
        game.fire(
            host,
            seat.get() as i32,
            [-512.0, y, 10.0],
            [1.0, 0.0, 0.0],
            Weapon::Rail,
        );
    }
}

fn measure(count: usize, shots: bool) {
    let (mut game, mut host, seat) = range_with(count);
    let mut t = START;
    for _ in 0..WARMUP {
        t += FRAME_MS;
        frame(&mut game, &mut host, seat, t, shots);
    }
    let mut micros = Vec::with_capacity(FRAMES as usize);
    for _ in 0..FRAMES {
        t += FRAME_MS;
        let began = Instant::now();
        frame(&mut game, &mut host, seat, t, shots);
        micros.push(began.elapsed().as_secs_f64() * 1e6);
    }
    micros.sort_by(f64::total_cmp);
    let mean = micros.iter().sum::<f64>() / micros.len() as f64;
    let at = |q: f64| micros[((micros.len() - 1) as f64 * q) as usize];
    println!(
        "range server frame, {count} dummies{}: mean {mean:.1} us, p50 {:.1} us, p99 {:.1} us over {FRAMES} frames ({}; map {})",
        if shots { " + 1 rail shot" } else { "" },
        at(0.5),
        at(0.99),
        host_label(),
        if std::env::var_os("RANGE_BSP").is_some() {
            "RANGE_BSP"
        } else {
            "brushless"
        },
    );
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn server_frame_cost_pose_and_link() {
    for count in [16, 64] {
        measure(count, false);
    }
}

#[test]
#[ignore = "timing: run with --release --ignored --nocapture"]
fn server_frame_cost_with_shots() {
    for count in [16, 64] {
        measure(count, true);
    }
}
