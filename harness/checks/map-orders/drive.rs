//! The Rust arm of the map-orders check: `map`,
//! `devmap`, `spmap` and `spdevmap` composed by
//! `server::Server::operator_orders`, effects performed
//! the way C logs them (level read, cvar writes around
//! the spawn, `sv_cheats` after). Generated words the
//! operator entry does not claim (bare `sp`, near
//! misses, high bytes: the old check asked the decision
//! with them directly) fall back to `server::map_order`
//! over the typed word, composed the same way. Both arms
//! read the same stream (check.py) and print the log
//! byte for byte.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: every command a plain map). `drive --faults`
//! prints FAULTS.

use std::io::Write;

use formats::words::Tokens;
use server::{
    MapOrder, OperatorFacts, OrderEffect, OrderFacts, Server, map_file_name, map_order,
};

/// Faults this program can put in: the eight classes the
/// pre-M3.9b `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 10;
/// Every command a plain map (the negative test), as the
/// old stub library answered.
const STUB: u32 = 1000;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

/// The spawn sequence logged as C logs it: the gametype
/// get, the order's cvar writes, the spawn, `sv_cheats`.
fn log_spawn(out: &mut impl Write, map: &[u8], mut order: MapOrder, fault: u32) {
    if fault == 3 && order.single_player {
        order.cheats = false;
    }
    if fault == 4 && !order.single_player && order.cheats {
        order.kick_bots = false;
    }
    if fault == 6 && order.single_player {
        order.kick_bots = false;
    }
    writeln!(out, "get g_gametype 0 38").unwrap();
    let spawn = |out: &mut dyn Write| {
        out.write_all(b"spawn ").unwrap();
        out.write_all(map).unwrap();
        writeln!(out, " {}", u8::from(order.kick_bots)).unwrap();
    };
    if fault == 10 {
        spawn(out);
    }
    if order.single_player {
        let gametype = order.gametype.unwrap_or(2);
        let gametype = if fault == 7 && gametype == 2 {
            3
        } else {
            gametype
        };
        writeln!(out, "setvalue g_gametype {gametype}").unwrap();
        if fault != 8 {
            writeln!(out, "setvalue g_doWarmup 0").unwrap();
            writeln!(out, "setlatched sv_maxclients 8").unwrap();
        }
    } else if let Some(gametype) = order.gametype
        && !(fault == 5 && gametype == 0)
    {
        writeln!(out, "setvalue g_gametype {gametype}").unwrap();
    }
    if fault != 10 {
        spawn(out);
    }
    writeln!(out, "set sv_cheats {}", u8::from(order.cheats)).unwrap();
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
        let have = fields[1] != "0";
        let gametype: i32 = fields[2].parse().expect("gametype");
        let word = unhex(fields[3]);
        let map = unhex(fields[4]);
        out.write_all(format!("case {index}: '").as_bytes()).unwrap();
        out.write_all(&word).unwrap();
        out.write_all(b"' '").unwrap();
        out.write_all(&map).unwrap();
        writeln!(out, "' have {} gametype {gametype}", u8::from(have)).unwrap();
        // The host's level-file existence check, logged as
        // the reference logs its read.
        out.write_all(b"read ").unwrap();
        out.write_all(&map_file_name(&map)).unwrap();
        out.write_all(b"\n").unwrap();
        let present = have || fault == 9;
        if fault == STUB {
            if present {
                let saved = &map[..map.len().min(63)];
                log_spawn(
                    &mut out,
                    saved,
                    MapOrder {
                        single_player: false,
                        cheats: false,
                        kick_bots: false,
                        gametype: None,
                    },
                    0,
                );
            } else {
                out.write_all(b"print: Can't find map ").unwrap();
                out.write_all(&map_file_name(&map)).unwrap();
                out.write_all(b"\n").unwrap();
            }
            continue;
        }
        let presented: &[u8] = match fault {
            1 if word == b"DevMap" => b"map",
            2 if word.first() == Some(&b'S') || word.get(1) == Some(&b'P') => b"map",
            _ => &word,
        };
        let mut server = Server::new();
        let facts = OperatorFacts {
            running: true,
            map_name: b"aggressor",
            seat_limit: 0,
            scores: &[],
            addresses: &[],
            serverinfo: &[],
            systeminfo: &[],
        };
        let order_facts = OrderFacts {
            gametype,
            map_present: present,
            ..OrderFacts::default()
        };
        // Only the map family goes through the operator
        // entry; `map_restart` is claimed there too, but
        // as the restart command, not a map order.
        let claimed = [b"map".as_slice(), b"devmap", b"spmap", b"spdevmap"]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(presented));
        let outcome = claimed.then(|| {
            server
                .operator_orders(&Tokens::from_words(&[presented, &map]), &facts, &order_facts)
                .expect("map family is ours")
        });
        match outcome {
            Some(outcome) => {
                for effect in outcome.effects {
                    match effect {
                        OrderEffect::Print(line) => {
                            out.write_all(b"print: ").unwrap();
                            out.write_all(&line.text).unwrap();
                        }
                        OrderEffect::Spawn {
                            map,
                            order,
                            respawn,
                        } => {
                            // The map family is never the
                            // map_restart respawn path: C writes
                            // sv_cheats after these spawns
                            // (log_spawn logs it), where a respawn
                            // writes none. Asserting the field
                            // keeps that distinction checked, not
                            // pattern-matched away.
                            assert!(!respawn, "map family spawn is not a respawn");
                            log_spawn(&mut out, &map, order, fault)
                        }
                        other => panic!("map family only prints and spawns: {other:?}"),
                    }
                }
            }
            None => {
                // A word the operator entry does not claim:
                // the decision over the typed word, composed
                // as the claimed names compose it.
                if present {
                    let saved = &map[..map.len().min(63)];
                    log_spawn(&mut out, saved, map_order(presented, gametype), fault);
                } else {
                    out.write_all(b"print: Can't find map ").unwrap();
                    out.write_all(&map_file_name(&map)).unwrap();
                    out.write_all(b"\n").unwrap();
                }
            }
        }
    }
    writeln!(out, "done").unwrap();
}
