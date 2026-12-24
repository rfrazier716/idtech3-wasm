//! The Rust arm of the seat lookup check: which player an
//! operator means, asked of `server::Server::player_by_handle`
//! and `player_by_number` over generated seatings. Both arms
//! read the same stream (check.py) and print the chosen seat
//! and the refusal lines byte for byte.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: a domain that does nothing). `drive --faults`
//! prints FAULTS.

use std::io::Write;

use server::{PlayerLookup, SeatState, Server};

/// Faults this program can put in: the nine classes the
/// pre-M3.9a `faults.c` spoiled through the binder, plus
/// two print spoils (README, "Faults").
const FAULTS: u32 = 11;
/// A domain that does nothing (the negative test): nobody
/// is ever found and nothing prints, as the old stub
/// library answered.
const STUB: u32 = 1000;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn refused(text: Vec<u8>) -> PlayerLookup {
    PlayerLookup::Refused(vec![server::lobby::Line {
        developer: false,
        text,
    }])
}

fn miss(handle: &[u8]) -> PlayerLookup {
    let mut text = b"Player ".to_vec();
    text.extend_from_slice(handle);
    text.extend_from_slice(b" is not on the server\n");
    refused(text)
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
    let mut sequence = 0;
    while let Some(head) = lines.next() {
        let fields: Vec<&str> = head.split(' ').collect();
        assert_eq!(fields[0], "sequence");
        let seat_limit: usize = fields[1].parse().expect("maxclients");
        let mut server = Server::new();
        server.resize(64, 0);
        for seat in 0..64 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let slot = &mut server.seats_mut()[seat];
            slot.state = if fields[1] == "0" {
                SeatState::Free
            } else {
                SeatState::Active
            };
            slot.name = unhex(fields[2]);
        }
        for step in 0..30 {
            let line = lines.next().expect("step line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "step");
            let running = fields[1] != "0";
            let argc: usize = fields[2].parse().expect("argc");
            let handle = unhex(fields[3]);
            let asked: Option<&[u8]> = (argc > 1).then_some(&handle[..]);

            // By handle.
            let lookup = if fault == STUB {
                PlayerLookup::Refused(Vec::new())
            } else if fault == 3 && asked == Some(&[][..]) && running {
                miss(&handle)
            } else if fault == 5
                && running
                && asked.is_some_and(|h| h.iter().all(u8::is_ascii_digit))
            {
                // A number that misses is not tried as a name.
                let number: i32 = asked.unwrap().iter().fold(0i32, |n, d| {
                    n.wrapping_mul(10).wrapping_add(i32::from(d - b'0'))
                });
                match usize::try_from(number)
                    .ok()
                    .filter(|&s| s < seat_limit && server.seats()[s].state != SeatState::Free)
                {
                    Some(seat) => PlayerLookup::Seat(seat),
                    None => miss(&handle),
                }
            } else {
                let cut;
                let asked = if fault == 1 {
                    cut = asked.map(|h| &h[..h.len().min(3)]);
                    cut
                } else {
                    asked
                };
                let limit = if fault == 2 {
                    seat_limit.saturating_sub(1)
                } else {
                    seat_limit
                };
                let mut lookup = server.player_by_handle(asked, running, limit);
                if fault == 4 {
                    // The last exact duplicate, not the first.
                    if let PlayerLookup::Seat(seat) = lookup {
                        let name = server.seats()[seat].name.clone();
                        if let Some(last) = (seat + 1..seat_limit.min(64)).rev().find(|&s| {
                            server.seats()[s].state != SeatState::Free
                                && server.seats()[s].name == name
                        }) {
                            lookup = PlayerLookup::Seat(last);
                        }
                    }
                }
                if fault == 1 {
                    // The miss line quotes the whole handle, as
                    // C prints the argument it was given.
                    if matches!(&lookup, PlayerLookup::Refused(lines)
                        if lines.iter().any(|l| l.text.starts_with(b"Player ")))
                    {
                        lookup = miss(&handle);
                    }
                }
                if fault == 10 {
                    if let PlayerLookup::Refused(lines) = &mut lookup {
                        for line in lines.iter_mut() {
                            if line.text.starts_with(b"Player ") {
                                line.text = b"Player  is not on the server\n".to_vec();
                            }
                        }
                    }
                }
                lookup
            };
            print_lookup(
                &mut out, sequence, step, b"handle", argc, &handle, lookup, fault,
            );

            // By number.
            let lookup = if fault == STUB {
                PlayerLookup::Refused(Vec::new())
            } else {
                let stripped;
                let asked = if fault == 7 {
                    stripped = asked.map(|h| h.strip_prefix(b"-").unwrap_or(h));
                    stripped
                } else {
                    asked
                };
                let limit = if fault == 6 {
                    seat_limit.saturating_sub(1)
                } else {
                    seat_limit
                };
                let mut lookup = server.player_by_number(asked, running, limit);
                if fault == 7 {
                    // The bad-slot line quotes the whole text.
                    if let PlayerLookup::Refused(lines) = &mut lookup {
                        for line in lines.iter_mut() {
                            if line.text.starts_with(b"Bad slot number: ") {
                                let mut text = b"Bad slot number: ".to_vec();
                                text.extend_from_slice(&handle);
                                text.push(b'\n');
                                line.text = text;
                            }
                        }
                    }
                }
                if let PlayerLookup::Refused(lines) = &mut lookup {
                    for line in lines.iter_mut() {
                        if fault == 8 && line.text.starts_with(b"Client ") {
                            // Empty seat worded as out of range.
                            let number = line
                                .text
                                .strip_prefix(b"Client ")
                                .and_then(|rest| rest.strip_suffix(b" is not active\n"))
                                .expect("empty-seat line");
                            let mut text = b"Bad client slot: ".to_vec();
                            text.extend_from_slice(number);
                            text.push(b'\n');
                            line.text = text;
                        }
                        if fault == 9 && line.text.starts_with(b"Bad client slot: ") {
                            // The wrong number quoted.
                            let number: i32 = std::str::from_utf8(
                                line.text
                                    .strip_prefix(b"Bad client slot: ")
                                    .and_then(|rest| rest.strip_suffix(b"\n"))
                                    .expect("bad-slot line"),
                            )
                            .expect("number text")
                            .parse()
                            .expect("number");
                            line.text = format!("Bad client slot: {}\n", number + 1).into_bytes();
                        }
                    }
                }
                lookup
            };
            print_lookup(
                &mut out, sequence, step, b"number", argc, &handle, lookup, fault,
            );
        }
        sequence += 1;
    }
    writeln!(out, "done").unwrap();
}

#[allow(clippy::too_many_arguments)]
fn print_lookup(
    out: &mut impl Write,
    sequence: usize,
    step: usize,
    kind: &[u8],
    argc: usize,
    handle: &[u8],
    lookup: PlayerLookup,
    fault: u32,
) {
    let (seat, lines) = match lookup {
        PlayerLookup::Seat(seat) => (seat as i32, Vec::new()),
        PlayerLookup::Refused(lines) => (-1, lines),
    };
    write!(out, "{sequence}.{step} ").unwrap();
    out.write_all(kind).unwrap();
    write!(out, " ").unwrap();
    if argc > 1 {
        out.write_all(handle).unwrap();
    } else {
        write!(out, "-").unwrap();
    }
    writeln!(out, ": {seat}").unwrap();
    for line in lines {
        if fault == 11 && line.text == b"No player specified.\n" {
            continue;
        }
        out.write_all(&line.text).unwrap();
    }
}
