//! The Rust arm of the bannum check: `banUser` and
//! `banClient` composed by
//! `server::Server::operator_orders` over generated
//! rooms, as the host asks it, effects performed the way
//! the host performs them: prints, and the authorize
//! half modeled from the stream's authorize state (bad,
//! unresolved, resolved; the resolution stand-in's lines
//! and packet as the C driver logs them). Nobody is
//! dropped. Both arms read the same stream (check.py)
//! and print the console byte for byte.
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
/// An empty outcome (the negative test): nobody banned,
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

fn peer(kind: u8, seat: usize) -> SeatOccupant {
    let mut address = [0; 16];
    address[0] = 10 + seat as u8;
    address[3] = seat as u8;
    SeatOccupant::Client(Peer {
        kind,
        address,
        port: 27960,
        scope: 0,
    })
}

/// The authorize half as the host performs it over the
/// stream's authorize state: `auth_type` 1 is `NA_BAD`
/// (silent), `auth_ip0` 0 resolves through the stand-in
/// (9.8.7.6), otherwise the cached 5.0.0.0 is sent to.
fn ban_authorize(
    out: &mut impl Write,
    seat: usize,
    auth_type: i32,
    auth_ip0: i32,
    fault: u32,
) {
    if auth_type == 1 {
        return;
    }
    let dest = if auth_ip0 == 0 {
        writeln!(out, "Resolving authorize.quake3arena.com").unwrap();
        writeln!(out, "lookup authorize.quake3arena.com").unwrap();
        writeln!(
            out,
            "authorize.quake3arena.com resolved to 9.8.7.6:27952"
        )
        .unwrap();
        "9.8.7.6"
    } else {
        "5.0.0.0"
    };
    writeln!(out, "oob {dest} banUser {}.0.0.{seat}", 10 + seat).unwrap();
    if fault != 8 {
        writeln!(out, "p{seat} was banned from coming back").unwrap();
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
        let auth_type: i32 = fields[5].parse().expect("authorize type");
        let auth_ip0: i32 = fields[6].parse().expect("authorize ip");
        let mut argv1 = unhex(fields[7]);
        let mut server = Server::new();
        server.resize(16, 0);
        let mut occupied = [false; 16];
        let mut host_seat = [false; 16];
        for seat in 0..16 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let state: i32 = fields[1].parse().expect("state");
            let kind: i32 = fields[2].parse().expect("type");
            occupied[seat] = state != 0;
            host_seat[seat] = kind == 2;
            let slot = &mut server.seats_mut()[seat];
            slot.name = format!("p{seat}").into_bytes();
            slot.state = if state != 0 {
                SeatState::Active
            } else {
                SeatState::Free
            };
            slot.occupant = match kind {
                0 if fault == 2 => peer(peer_kind::LOOPBACK, seat),
                0 => SeatOccupant::Bot,
                2 if fault != 1 => peer(peer_kind::LOOPBACK, seat),
                _ => peer(peer_kind::IP, seat),
            };
        }
        writeln!(out, "{index}:").unwrap();
        index += 1;
        if fault == STUB {
            continue;
        }
        // Whether the lookup names a seat, for the spoils
        // that only bite after a successful lookup (the
        // old faults sat behind it). Names are `p<seat>`;
        // a numeric handle names its seat directly.
        let found = if running && argc == 2 {
            let numeric = argv1.iter().all(u8::is_ascii_digit) && !argv1.is_empty();
            let seat = if numeric {
                std::str::from_utf8(&argv1)
                    .ok()
                    .and_then(|text| text.parse::<usize>().ok())
            } else if argv0 == "banUser" {
                (0..maxclients).find(|&seat| {
                    occupied[seat] && argv1 == format!("p{seat}").as_bytes()
                })
            } else {
                None
            };
            seat.filter(|&seat| seat < maxclients && occupied[seat])
        } else {
            None
        };
        let word: &[u8] = if fault == 3 && found.is_some() {
            b"kickall"
        } else {
            argv0.as_bytes()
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
            .expect("ban family is ours");
        let mut effects = outcome.effects;
        if fault == 5 {
            effects.retain(|effect| {
                !matches!(effect, OrderEffect::Print(line)
                    if line.text == b"Cannot kick host player\n")
            });
        }
        if fault == 6
            && let Some(seat) = found
        {
            effects.insert(
                0,
                OrderEffect::Print(server::lobby::Line {
                    developer: false,
                    text: format!("Player {seat} is not on the server\n").into_bytes(),
                }),
            );
        }
        if fault == 7
            && let Some(seat) = found
            && host_seat[seat]
            && effects.iter().any(|effect| {
                matches!(effect, OrderEffect::Print(line)
                    if line.text == b"Cannot kick host player\n")
            })
        {
            // The refusal bypassed: the packet is sent for
            // the host's seat.
            effects = vec![OrderEffect::BanAuthorize { seat }];
        }
        for effect in effects {
            match effect {
                OrderEffect::Print(line) => out.write_all(&line.text).unwrap(),
                OrderEffect::BanAuthorize { seat } => {
                    ban_authorize(&mut out, seat, auth_type, auth_ip0, fault)
                }
                OrderEffect::Drop { seat, reason } => {
                    writeln!(out, "drop {seat}: {}", String::from_utf8_lossy(&reason))
                        .unwrap();
                }
                other => panic!("ban family only prints and authorizes: {other:?}"),
            }
        }
    }
    writeln!(out, "done").unwrap();
}
