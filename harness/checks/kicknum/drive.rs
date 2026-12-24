//! The Rust arm of the kicknum check: `kicknum` and
//! `clientkick` composed by
//! `server::Server::operator_orders` over generated
//! rooms, as the host asks it, effects performed the way
//! the host performs them (prints, the drop logged with
//! reason, the zombie stamp after). Both arms read the
//! same stream (check.py) and print the console byte for
//! byte.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: an empty outcome). `drive --faults` prints FAULTS.

use std::io::Write;

use formats::words::Tokens;
use server::peer_kind;
use server::{
    OperatorFacts, OrderEffect, OrderFacts, Peer, SeatOccupant, SeatState, Server,
};

/// Faults this program can put in: the six classes the
/// pre-M3.9b `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 8;
/// An empty outcome (the negative test): nobody dropped,
/// nothing said, as the old stub library answered.
const STUB: u32 = 1000;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn peer(kind: u8) -> SeatOccupant {
    SeatOccupant::Client(Peer {
        kind,
        address: [10, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        port: 27960,
        scope: 0,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let stream = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: u32 = args.get(2).map(|a| a.parse().expect("fault")).unwrap_or(0);
    let mut lines = stream.lines();
    let mut out = std::io::stdout().lock();
    let mut index = 0;
    while let Some(head) = lines.next() {
        let fields: Vec<&str> = head.split(' ').collect();
        assert_eq!(fields[0], "case");
        let running = fields[1] != "0";
        let maxclients: usize = fields[2].parse().expect("maxclients");
        let argc: usize = fields[3].parse().expect("argc");
        let argv0 = fields[4];
        let time: i32 = fields[5].parse().expect("time");
        let mut argv1 = unhex(fields[6]);
        let mut server = Server::new();
        server.resize(16, 0);
        let mut occupied = [false; 16];
        for seat in 0..16 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let state: i32 = fields[1].parse().expect("state");
            let kind: i32 = fields[2].parse().expect("type");
            occupied[seat] = state != 0;
            let slot = &mut server.seats_mut()[seat];
            slot.name = format!("p{seat}").into_bytes();
            slot.state = if state != 0 {
                SeatState::Active
            } else {
                SeatState::Free
            };
            slot.occupant = match kind {
                // NA_BOT: a bot, unless fault 2 counts bots
                // as the host.
                0 if fault == 2 => peer(peer_kind::LOOPBACK),
                0 => SeatOccupant::Bot,
                // NA_LOOPBACK: the host, unless fault 1
                // presents it as a plain client.
                2 if fault != 1 => peer(peer_kind::LOOPBACK),
                _ => peer(peer_kind::IP),
            };
        }
        writeln!(out, "{index}:").unwrap();
        index += 1;
        if fault == STUB {
            continue;
        }
        // Whether the number lookup names a seat, for the
        // spoils that only bite after a successful lookup
        // (the old faults sat behind it).
        let found = if running
            && argc == 2
            && argv1.iter().all(u8::is_ascii_digit)
        {
            let seat: usize = std::str::from_utf8(&argv1)
                .ok()
                .and_then(|text| text.parse().ok())
                .unwrap_or(usize::MAX);
            (seat < maxclients && occupied.get(seat).copied().unwrap_or(false))
                .then_some(seat)
        } else {
            None
        };
        let word: &[u8] = match fault {
            3 if found.is_some() => b"kickall",
            7 if argv0 == "kicknum" => b"KickNum",
            7 => b"ClientKick",
            _ => argv0.as_bytes(),
        };
        if fault == 4
            && let Some(seat) = found
        {
            argv1 = format!("{}", seat + 1).into_bytes();
        }
        let mut words: Vec<&[u8]> = vec![word];
        for n in 1..argc {
            words.push(if n == 1 { &argv1 } else { b"x" });
        }
        let facts = OperatorFacts {
            running,
            map_name: b"aggressor",
            seat_limit: maxclients,
            scores: &[],
            addresses: &[],
            serverinfo: &[],
            systeminfo: &[],
        };
        let outcome = server
            .operator_orders(&Tokens::from_words(&words), &facts, &OrderFacts::default())
            .expect("kicknum family is ours");
        let mut effects = outcome.effects;
        if fault == 5 {
            effects.retain(|effect| {
                !matches!(effect, OrderEffect::Print(line)
                    if line.text == b"Cannot kick host player\n")
            });
        }
        if fault == 6
            && let Some(seat) = found
            && let Some(at) = effects
                .iter()
                .position(|effect| matches!(effect, OrderEffect::Drop { .. }))
        {
            effects.insert(
                at,
                OrderEffect::Print(server::lobby::Line {
                    developer: false,
                    text: format!("Player {seat} is not on the server\n").into_bytes(),
                }),
            );
        }
        let mut dropped = [false; 16];
        for effect in effects {
            match effect {
                OrderEffect::Print(line) => out.write_all(&line.text).unwrap(),
                OrderEffect::Drop { seat, reason } => {
                    writeln!(out, "drop {seat}: {}", String::from_utf8_lossy(&reason))
                        .unwrap();
                    dropped[seat] = true;
                }
                other => panic!("kicknum only prints and drops: {other:?}"),
            }
        }
        if fault != 8 {
            for (seat, stamp) in dropped.iter().enumerate() {
                if *stamp {
                    writeln!(out, "zombie {seat} {time}").unwrap();
                }
            }
        }
    }
    writeln!(out, "done").unwrap();
}
