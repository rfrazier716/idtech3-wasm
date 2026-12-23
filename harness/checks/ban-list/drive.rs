//! The Rust arm of the ban list check: the operator's `banaddr`, `exceptaddr`, `bandel` and
//! `exceptdel`, answered by `server::Lobby::bans` over the seats the reference names, with the
//! list printed after each command in listbans' layout. Both arms read the same stream (check.py).
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's answer; 1..=FAULTS: that
//! fault is put in; STUB: a lobby that does nothing). `drive --faults` prints FAULTS.

use std::collections::HashMap;
use std::io::Write;

use server::lobby::{BanFacts, BanOrder, BanSeat, Lobby, Spelled};
use server::{Address, Family};

/// Faults this program can put in (each spoils one input or the output).
const FAULTS: u32 = 7;
/// A lobby that does nothing (the negative test).
const STUB: u32 = 1000;

/// One seat as the reference's `svs.clients` holds it.
struct SeatRow {
    in_use: bool,
    address: Address,
    text: Vec<u8>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

/// A `res` line's text, after the word `res`: the address text, and what the host resolved it to.
fn resolution(rest: &str) -> (Vec<u8>, Option<Spelled>) {
    let words: Vec<&str> = rest.split(' ').collect();
    if words[1] == "none" {
        return (unhex(words[0]), None);
    }
    let mut address = Address {
        family: match words[2] {
            "loopback" => Family::Loopback,
            "v4" => Family::V4,
            _ => Family::V6,
        },
        bytes: [0; 16],
    };
    address.bytes.copy_from_slice(&unhex(words[3]));
    (
        unhex(words[0]),
        Some(Spelled {
            address,
            text: unhex(words[4]),
        }),
    )
}

/// The command as a fault spoils it: its order, and its arguments.
fn spoiled_order(name: &str, fault: u32) -> BanOrder {
    match (name, fault) {
        ("banaddr", _) => BanOrder::Add { exception: false },
        // exceptaddr done as banaddr
        ("exceptaddr", 1) => BanOrder::Add { exception: false },
        ("exceptaddr", _) => BanOrder::Add { exception: true },
        ("bandel", _) => BanOrder::Delete { exception: false },
        _ => BanOrder::Delete { exception: true },
    }
}

fn spoiled_argv(argv: &[Vec<u8>], fault: u32) -> Vec<Vec<u8>> {
    let mut argv = argv.to_vec();
    // the delete by number one too high
    if fault == 2
        && argv.len() == 2
        && let Ok(number) = std::str::from_utf8(&argv[1]).unwrap_or("x").parse::<i32>()
    {
        argv[1] = (number + 1).to_string().into_bytes();
    }
    // the mask argument of a clientnum ban ignored
    if fault == 5 && argv.len() == 3 {
        argv.truncate(2);
    }
    argv
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let text = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: u32 = args.get(2).map_or(0, |a| a.parse().expect("fault"));

    let mut resolved: HashMap<Vec<u8>, Option<Spelled>> = HashMap::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("res ") {
            let (key, found) = resolution(rest);
            resolved.insert(key, found);
        }
    }
    let mut resolve = |text: &[u8]| resolved.get(text).cloned().flatten();

    let mut out = Vec::new();
    let mut lobby = Lobby::new();
    let mut seats: Vec<SeatRow> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[0] {
            // a session starts with an empty list and the seats it names
            "sequence" => {
                lobby = Lobby::new();
                seats.clear();
            }
            "seat" => seats.push(SeatRow {
                in_use: words[2] == "1",
                address: Address {
                    family: match words[3] {
                        "loopback" => Family::Loopback,
                        "v4" => Family::V4,
                        "v6" => Family::V6,
                        _ => Family::Other,
                    },
                    bytes: unhex(words[4]).try_into().expect("16 bytes"),
                },
                text: unhex(words[5]),
            }),
            "step" => {
                if fault == STUB {
                    continue;
                }
                let (sequence, step) = (words[1], words[2]);
                let name = words[3];
                let argc: usize = words[5].parse().expect("argc");
                let argv = spoiled_argv(
                    &(0..argc).map(|i| unhex(words[6 + i])).collect::<Vec<_>>(),
                    fault,
                );
                let views: Vec<BanSeat<'_>> = seats
                    .iter()
                    .map(|seat| BanSeat {
                        in_use: seat.in_use || fault == 4,
                        address: seat.address,
                        text: &seat.text,
                    })
                    .collect();
                let facts = BanFacts {
                    running: words[4] == "1" || fault == 3,
                    ban_file: false,
                    seats: &views,
                };
                let argv_refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
                let order = spoiled_order(name, fault);
                let mut console = lobby.bans(order, &argv_refs, &facts, &mut resolve).console;

                // printed as the reference's driver prints it: the command, its console, the list
                let argument = |i: usize| argv.get(i).map_or(b"-".to_vec(), Clone::clone);
                out.extend(format!("{sequence}.{step} {name} ").as_bytes());
                out.extend(argument(1));
                out.push(b' ');
                out.extend(argument(2));
                out.extend(b":\n");
                if fault == 6 {
                    console.pop();
                }
                for line in &console {
                    let mut text = line.text.clone();
                    if fault == 7 {
                        text = String::from_utf8_lossy(&text).replace("Deleting", "Deleted").into_bytes();
                    }
                    out.extend(text);
                }
                let listing_facts = BanFacts {
                    running: true,
                    ban_file: false,
                    seats: &views,
                };
                for line in lobby.bans(BanOrder::List, &[b"listbans"], &listing_facts, &mut resolve).console {
                    out.extend(line.text);
                }
            }
            _ => {}
        }
    }
    out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&out).expect("stdout");
}
