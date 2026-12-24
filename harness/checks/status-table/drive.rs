//! The Rust arm of the status table check: the operator's
//! `status` composed by `server::Server::operator_command`
//! over generated seats, as the host asks it. Both arms
//! read the same stream (check.py) and print the console
//! byte for byte.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: a domain that does nothing). `drive --faults`
//! prints FAULTS.

use std::io::Write;

use formats::words::Tokens;
use server::{OperatorEffect, OperatorFacts, SeatState, Server};

/// Faults this program can put in: the eight classes the
/// pre-M3.9a `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 10;
/// A domain that does nothing (the negative test): the
/// table has no text, as the old stub library answered.
const STUB: u32 = 1000;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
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
        let seat_limit: usize = fields[2].parse().expect("maxclients");
        let mut map_name = unhex(fields[3]);
        let mut server = Server::new();
        server.resize(16, 0);
        let mut scores = Vec::new();
        let mut addresses = Vec::new();
        for seat in 0..16 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let number = |at: usize| fields[at].parse::<i32>().expect("number");
            let (state, ping, rate, score) = (number(1), number(2), number(3), number(4));
            let mut name = unhex(fields[5]);
            addresses.push(unhex(fields[6]));
            scores.push(score);
            let slot = &mut server.seats_mut()[seat];
            slot.state = match state {
                0 => SeatState::Free,
                1 if fault == 2 => SeatState::Connected,
                1 => SeatState::Zombie,
                2 => SeatState::Connected,
                3 if fault == 3 => SeatState::Connected,
                3 => SeatState::Primed,
                _ => SeatState::Active,
            };
            if fault == 4 && name.first() == Some(&b'^') && name.len() > 1 {
                name.drain(..2);
            }
            slot.name = name;
            slot.timing.ping = if fault == 7 && ping >= 9999 {
                9998
            } else {
                ping
            };
            slot.settings.rate = if fault == 6 { ping } else { rate };
        }
        if fault == 1 {
            map_name.clear();
        }
        if fault == 9 {
            running = true;
        }
        writeln!(out, "{index}:").unwrap();
        index += 1;
        if fault == STUB {
            continue;
        }
        let address_refs: Vec<&[u8]> = addresses.iter().map(Vec::as_slice).collect();
        let facts = OperatorFacts {
            running,
            map_name: &map_name,
            seat_limit,
            scores: &scores,
            addresses: &address_refs,
            serverinfo: &[],
            systeminfo: &[],
        };
        let outcome = server
            .operator_command(&Tokens::from_words(&[b"status"]), &facts)
            .expect("status is ours");
        let mut effects = outcome.effects;
        if fault == 10 {
            // The trailing blank line dropped.
            if matches!(effects.last(), Some(OperatorEffect::Print(line)) if line.text == b"\n") {
                effects.pop();
            }
        }
        for effect in effects {
            let OperatorEffect::Print(mut line) = effect else {
                panic!("status only prints");
            };
            let is_row = line
                .text
                .first()
                .is_some_and(|b| b.is_ascii_digit() || *b == b' ')
                && line.text.windows(2).any(|w| w == b"^7");
            if fault == 5 && is_row {
                // Seats counted from one.
                let seat: i32 = std::str::from_utf8(&line.text[..2])
                    .expect("seat number")
                    .trim()
                    .parse()
                    .expect("seat number");
                line.text[..2].copy_from_slice(format!("{:2}", seat + 1).as_bytes());
            }
            if fault == 8 && is_row {
                line.text.truncate(60);
            }
            out.write_all(&line.text).unwrap();
        }
    }
    writeln!(out, "done").unwrap();
}
