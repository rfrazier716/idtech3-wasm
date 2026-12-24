//! The Rust arm of the map-restart check: `map_restart`
//! composed by `server::Server::operator_orders` over
//! generated situations, effects performed the way C
//! logs them (prints, the warmup configstring, the
//! respawn spawn, the result line). Both arms read the
//! same stream (check.py) and print the log byte for
//! byte.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: every restart ignored). `drive --faults` prints
//! FAULTS.

use std::io::Write;

use formats::words::Tokens;
use server::{OperatorFacts, OrderEffect, OrderFacts, Server, restart_delay};

/// Faults this program can put in: the eight classes the
/// pre-M3.9b `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 10;
/// Every restart ignored (the negative test), as the old
/// stub library answered.
const STUB: u32 = 1000;

/// The delay argument: `None` absent, `Some` present
/// (possibly empty).
fn delay_arg(text: &str) -> Option<Vec<u8>> {
    match text {
        "-" => None,
        "=" => Some(Vec::new()),
        _ => Some(
            (0..text.len() / 2)
                .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
                .collect(),
        ),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let stream = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: u32 = args.get(2).map(|a| a.parse().expect("fault")).unwrap_or(0);
    let mut out = std::io::stdout().lock();
    for (index, head) in stream.lines().enumerate() {
        let fields: Vec<&str> = head.split(' ').collect();
        assert_eq!(fields[0], "case");
        let frame: i32 = fields[1].parse().expect("frame");
        let server_id: i32 = fields[2].parse().expect("id");
        let running = fields[3] != "0";
        let pending: i32 = fields[4].parse().expect("pending");
        let time: i32 = fields[5].parse().expect("time");
        let warmup = fields[6];
        let changed_max = fields[7] != "0";
        let changed_gt = fields[8] != "0";
        let mut delay = delay_arg(fields[9]);
        writeln!(
            out,
            "case {index}: arg '{}' frame {frame} id {server_id} running {} pending {pending} time {time} warmup {warmup} changed {}/{}",
            delay
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or("(none)".into()),
            u8::from(running),
            u8::from(changed_max),
            u8::from(changed_gt),
        )
        .unwrap();
        if fault == STUB {
            writeln!(out, "result 0 delay 0 restartTime {pending}").unwrap();
            continue;
        }
        if fault == 2
            && delay.as_deref().is_some_and(|arg| arg.first() == Some(&b' '))
        {
            delay = Some(b"0".to_vec());
        }
        let mut server = Server::new();
        server.clocks_mut().map_time = time;
        server.clocks_mut().restart_at = if fault == 1 { 0 } else { pending };
        let facts = OperatorFacts {
            running,
            map_name: b"oa_dm1",
            seat_limit: 0,
            scores: &[],
            addresses: &[],
            serverinfo: &[],
            systeminfo: &[],
        };
        let order_facts = OrderFacts {
            warmup: warmup != "0",
            changed: fault != 4 && (changed_max || changed_gt),
            same_frame: frame == server_id,
            ..OrderFacts::default()
        };
        let mut words: Vec<&[u8]> = vec![b"map_restart"];
        if let Some(arg) = &delay {
            words.push(arg);
        }
        let outcome = server
            .operator_orders(&Tokens::from_words(&words), &facts, &order_facts)
            .expect("map_restart is ours");
        let mut result = 0;
        let mut result_delay = 0;
        let mut restart_time = pending;
        for effect in outcome.effects {
            match effect {
                OrderEffect::Print(line) => {
                    if fault == 7 && line.text == b"Server is not running.\n" {
                        continue;
                    }
                    if fault == 10 && line.text == b"variable change -- restarting.\n" {
                        continue;
                    }
                    out.write_all(b"print: ").unwrap();
                    out.write_all(&line.text).unwrap();
                }
                OrderEffect::WarmupConfigstring(at) => {
                    let delay_value = restart_delay(delay.as_deref());
                    if fault == 8 || (fault == 6 && delay_value < 0) {
                        result = 1;
                        result_delay = delay_value;
                        continue;
                    }
                    let at = if fault == 3 { at.wrapping_add(1000) } else { at };
                    restart_time = at;
                    if fault != 9 {
                        writeln!(out, "configstring 5 {at}").unwrap();
                    }
                }
                OrderEffect::Spawn { map, .. } => {
                    out.write_all(b"spawn ").unwrap();
                    out.write_all(&map).unwrap();
                    writeln!(out, " 0").unwrap();
                }
                OrderEffect::RestartInPlace { delay } => {
                    result = 1;
                    result_delay = if fault == 5 && delay == 5 { 0 } else { delay };
                }
                other => panic!("map_restart only prints, schedules, spawns, restarts: {other:?}"),
            }
        }
        writeln!(
            out,
            "result {result} delay {result_delay} restartTime {restart_time}"
        )
        .unwrap();
    }
    writeln!(out, "done").unwrap();
}
