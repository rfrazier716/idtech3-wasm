//! The Rust arm of the kicks check: `kick`, `kickall` and
//! `kickbots` composed by `server::Server::operator_orders`
//! over generated rooms, as the host asks it, effects
//! performed the way the host performs them (prints, drops
//! logged with reason, the zombie stamp after). Both arms
//! read the same stream (check.py) and print the console
//! byte for byte.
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

/// Faults this program can put in: the eight classes the
/// pre-M3.9b `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 10;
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
        let mut running = fields[1] != "0";
        let maxclients: usize = fields[2].parse().expect("maxclients");
        let argc: usize = fields[3].parse().expect("argc");
        let command: usize = fields[4].parse().expect("command");
        let argv1 = unhex(fields[5]);
        let mut server = Server::new();
        server.resize(16, 0);
        for seat in 0..16 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let state: i32 = fields[1].parse().expect("state");
            let kind: i32 = fields[2].parse().expect("type");
            let slot = &mut server.seats_mut()[seat];
            slot.name = unhex(fields[3]);
            slot.state = if state != 0 || fault == 4 {
                SeatState::Active
            } else {
                SeatState::Free
            };
            slot.occupant = match kind {
                // NA_BOT
                0 => SeatOccupant::Bot,
                // NA_LOOPBACK: the host, unless fault 3
                // presents it as a plain client.
                2 if fault != 3 => peer(peer_kind::LOOPBACK),
                _ => peer(peer_kind::IP),
            };
            if fault == 4 && state == 0 {
                // A free seat presented occupied, as a plain
                // client under its generated name.
                slot.occupant = peer(peer_kind::IP);
            }
        }
        if fault == 9 {
            running = true;
        }
        writeln!(out, "{index}:").unwrap();
        index += 1;
        if fault == STUB {
            continue;
        }
        let word: &[u8] = match (command, fault) {
            (0, _) => b"kick",
            (1, 1) => b"kickbots",
            (1, _) => b"kickall",
            (_, 2) => b"kickall",
            _ => b"kickbots",
        };
        let mut words: Vec<&[u8]> = vec![word];
        for n in 1..argc {
            words.push(if n == 1 { &argv1 } else { b"x" });
        }
        if fault == 10 && command == 0 {
            // A second word added to the kick line.
            words.push(b"x");
        }
        let seat_limit = if fault == 5 && command == 0 {
            maxclients.saturating_sub(1)
        } else {
            maxclients
        };
        let facts = OperatorFacts {
            running,
            map_name: b"aggressor",
            seat_limit,
            scores: &[],
            addresses: &[],
            serverinfo: &[],
            systeminfo: &[],
        };
        let outcome = server
            .operator_orders(&Tokens::from_words(&words), &facts, &OrderFacts::default())
            .expect("kick family is ours");
        let mut effects = outcome.effects;
        if fault == 6 {
            effects.retain(|effect| {
                !matches!(effect, OrderEffect::Print(line)
                    if line.text.starts_with(b"Player ")
                        && line.text.ends_with(b" is not on the server\n"))
            });
        }
        if fault == 7 {
            effects.retain(|effect| {
                !matches!(effect, OrderEffect::Print(line)
                    if line.text == b"Cannot kick host player\n")
            });
        }
        if fault == 8
            && effects.iter().any(|effect| {
                matches!(effect, OrderEffect::Print(line)
                    if line.text.starts_with(b"Player "))
            })
            && let Some(at) = effects
                .iter()
                .rposition(|effect| matches!(effect, OrderEffect::Drop { .. }))
        {
            effects.remove(at);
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
                other => panic!("kick family only prints and drops: {other:?}"),
            }
        }
        for (seat, stamp) in dropped.iter().enumerate() {
            if *stamp {
                writeln!(out, "zombie {seat} 777").unwrap();
            }
        }
    }
    writeln!(out, "done").unwrap();
}
