//! The Rust arm of the ban listing check: the operator's `rehashbans` reads each case's
//! ban file into `server::Lobby` and `listbans` prints the lines, as the reference's
//! `SV_ListBans_f` does (driver.c). Both arms read the same stream (check.py).
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's answer; 1..=FAULTS:
//! that fault is put in; STUB: a lobby that does nothing). `drive --faults` prints FAULTS.

use std::collections::HashMap;
use std::io::Write;

use server::lobby::{BanFacts, BanOrder, Lobby, Spelled};
use server::{Address, Family};

/// Faults this program can put in (each spoils one input or the output).
const FAULTS: u32 = 6;
/// A lobby that does nothing (the negative test).
const STUB: u32 = 1000;

struct Case {
    number: usize,
    running: bool,
    entries: usize,
    file: Vec<u8>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

/// The stream: `res` lines (every address the host resolved) and `case` blocks.
fn parse(text: &str) -> (HashMap<Vec<u8>, Option<Spelled>>, Vec<Case>) {
    let mut resolved = HashMap::new();
    let mut cases: Vec<Case> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["res", text, "none"] => {
                resolved.insert(unhex(text), None);
            }
            ["res", text, "ok", family, bytes, adr] => {
                let mut address = Address {
                    family: match *family {
                        "loopback" => Family::Loopback,
                        "v4" => Family::V4,
                        _ => Family::V6,
                    },
                    bytes: [0; 16],
                };
                address.bytes.copy_from_slice(&unhex(bytes));
                resolved.insert(
                    unhex(text),
                    Some(Spelled {
                        address,
                        text: unhex(adr),
                    }),
                );
            }
            ["case", number, "running", running, "entries", entries] => cases.push(Case {
                number: number.parse().expect("case"),
                running: *running == "1",
                entries: entries.parse().expect("entries"),
                file: Vec::new(),
            }),
            ["file", hex] => {
                if let Some(case) = cases.last_mut() {
                    case.file = unhex(hex);
                }
            }
            _ => {}
        }
    }
    (resolved, cases)
}

/// The ban file as a fault spoils it.
fn spoiled_file(file: &[u8], fault: u32) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = file.split_inclusive(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    match fault {
        // kinds swapped
        1 => {
            for line in &mut lines {
                if let Some(first) = line.first_mut() {
                    *first = if *first == b'0' { b'1' } else { b'0' };
                }
            }
        }
        // the last entry lost
        2 => {
            lines.pop();
        }
        // subnets one bit wider
        3 => {
            for line in &mut lines {
                if let Some(space) = line.iter().rposition(|&b| b == b' ') {
                    let digits = String::from_utf8_lossy(&line[space + 1..]).trim().to_string();
                    if let Ok(subnet) = digits.parse::<i32>()
                        && subnet < 32
                    {
                        *line = [&line[..space + 1], (subnet + 1).to_string().as_bytes(), b"\n"].concat();
                    }
                }
            }
        }
        _ => {}
    }
    lines.concat()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let text = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: u32 = args.get(2).map_or(0, |a| a.parse().expect("fault"));
    let (resolved, cases) = parse(&text);
    let mut resolve = |text: &[u8]| resolved.get(text).cloned().flatten();

    let mut out = Vec::new();
    for case in &cases {
        // the header prints the generated running state, as the reference does
        out.extend(
            format!(
                "case {}: running {}, {} entries\n",
                case.number, u8::from(case.running), case.entries
            )
            .into_bytes(),
        );
        if fault == STUB {
            continue;
        }
        let running = case.running || fault == 4;
        let facts = BanFacts {
            running,
            ban_file: true,
            seats: &[],
        };
        let mut lobby = Lobby::new();
        // rehashbans: the host reads the file into the list
        lobby.bans(BanOrder::Rehash, &[b"rehashbans"], &facts, &mut resolve);
        lobby.read_bans(&spoiled_file(&case.file, fault), &mut resolve);
        let mut lines: Vec<Vec<u8>> = lobby
            .bans(BanOrder::List, &[b"listbans"], &facts, &mut resolve)
            .console
            .into_iter()
            .map(|line| line.text)
            .collect();
        if fault == 5 {
            lines.reverse();
        }
        for (at, line) in lines.iter().enumerate() {
            if fault == 6 && at == 0 {
                out.extend_from_slice(&line[..]);
            } else {
                out.extend_from_slice(b"| ");
                out.extend_from_slice(line);
            }
        }
    }
    out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&out).expect("stdout");
}
