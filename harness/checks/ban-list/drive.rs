//! The Rust arm of the ban list check: the operator's `banaddr`, `exceptaddr`, `bandel` and
//! `exceptdel`, answered by `server::Lobby::bans` over the seats the reference names, with the
//! list printed after each command in listbans' layout. Both arms read the same stream (check.py).
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's answer; 1..=FAULTS: that
//! fault is put in; STUB: a lobby that does nothing). `drive --faults` prints FAULTS.

use std::collections::HashMap;
use std::io::Write;

use server::lobby::{BanFacts, BanFile, BanOrder, BanSeat, Lobby, Spelled};
use server::{Address, Family};

/// Faults this program can put in. 1..=7 spoil one input or the output; 8..=16 restore the
/// classes the pre-M2.4a `faults.c` put in the rules themselves (README, "Faults"), through the
/// arguments, the console, or the list reloaded from its saved text.
const FAULTS: u32 = 16;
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
fn spoiled_order(name: &str, argv: &[Vec<u8>], fault: u32) -> BanOrder {
    let by_address = argv.get(1).is_some_and(|a| is_address(a));
    match (name, fault) {
        // the new entry judged as the other kind (put back once stored)
        ("banaddr", 16) => BanOrder::Add { exception: true },
        ("exceptaddr", 16) => BanOrder::Add { exception: false },
        ("banaddr", _) => BanOrder::Add { exception: false },
        // exceptaddr done as banaddr
        ("exceptaddr", 1) => BanOrder::Add { exception: false },
        ("exceptaddr", _) => BanOrder::Add { exception: true },
        // the wrong kind lifted by a delete by address
        ("bandel", 15) if by_address => BanOrder::Delete { exception: true },
        ("exceptdel", 15) if by_address => BanOrder::Delete { exception: false },
        ("bandel", _) => BanOrder::Delete { exception: false },
        _ => BanOrder::Delete { exception: true },
    }
}

/// `is_address` of `sv_ccmds.c`: a dot or a colon.
fn is_address(text: &[u8]) -> bool {
    text.iter().any(|&c| c == b'.' || c == b':')
}

/// An `address/N` argument with `N` changed by `change` (when it gives a value).
fn respell_mask(text: &[u8], change: impl Fn(i32) -> Option<i32>) -> Vec<u8> {
    let Some(at) = text.iter().position(|&c| c == b'/') else {
        return text.to_vec();
    };
    let Some(mask) = std::str::from_utf8(&text[at + 1..]).ok().and_then(|t| t.parse().ok()) else {
        return text.to_vec();
    };
    match change(mask) {
        Some(mask) => [&text[..=at], mask.to_string().as_bytes()].concat(),
        None => text.to_vec(),
    }
}

fn spoiled_argv(name: &str, argv: &[Vec<u8>], fault: u32) -> Vec<Vec<u8>> {
    let mut argv = argv.to_vec();
    let adds = name == "banaddr" || name == "exceptaddr";
    // the subnet stored one bit short
    if fault == 8 && adds {
        let shorter = |mask: i32| (9..=128).contains(&mask).then(|| mask - 1);
        if let Some(text) = argv.get_mut(1) {
            *text = respell_mask(text, shorter);
        }
        if let Some(text) = argv.get_mut(2)
            && let Some(mask) = std::str::from_utf8(text).ok().and_then(|t| t.parse().ok()).and_then(shorter)
        {
            *text = mask.to_string().into_bytes();
        }
    }
    // a delete's mask one bit long
    if fault == 13 && !adds && let Some(text) = argv.get_mut(1) {
        *text = respell_mask(text, |mask| (1..32).contains(&mask).then(|| mask + 1));
    }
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

/// The saved file's lines (`kind address subnet`), as `Lobby` writes them: the list in order.
fn saved_lines(file: &[u8]) -> Vec<Vec<u8>> {
    file.split_inclusive(|&b| b == b'\n').map(<[u8]>::to_vec).collect()
}

/// A saved line with its kind byte flipped.
fn flipped(line: &[u8]) -> Vec<u8> {
    let mut line = line.to_vec();
    line[0] = if line[0] == b'0' { b'1' } else { b'0' };
    line
}

/// Puts `file` back into the lobby as its list (a rehash of that text). The list only holds
/// subnets in 1..=32 and 1..=128, which a read keeps, so this loses nothing.
fn reload(lobby: &mut Lobby, file: &[u8], by_text: &HashMap<Vec<u8>, Spelled>) {
    let facts = BanFacts {
        running: true,
        ban_file: false,
        seats: &[],
    };
    lobby.bans(BanOrder::Rehash, &[b"rehashbans"], &facts, &mut |_| None);
    lobby.read_bans(file, &mut |text| by_text.get(text).cloned());
}

/// A supersede refusal, as words: `Error: T1 first supersedes [already existing] k2 second`.
/// The `already existing` form puts the new entry first (C's second refusal).
struct Refusal {
    title: Vec<u8>,
    first: Vec<u8>,
    kind: Vec<u8>,
    second: Vec<u8>,
    new_first: bool,
}

fn refusal(text: &[u8]) -> Option<Refusal> {
    let body = text.strip_prefix(b"Error: ")?.strip_suffix(b"\n")?;
    let words: Vec<&[u8]> = body.split(|&b| b == b' ').collect();
    let new_first = match words.len() {
        5 if words[2] == b"supersedes" => false,
        7 if words[2..5] == [&b"supersedes"[..], b"already", b"existing"] => true,
        _ => return None,
    };
    Some(Refusal {
        title: words[0].to_vec(),
        first: words[1].to_vec(),
        kind: words[words.len() - 2].to_vec(),
        second: words[words.len() - 1].to_vec(),
        new_first,
    })
}

impl Refusal {
    fn text(&self) -> Vec<u8> {
        let middle: &[u8] = if self.new_first { b" supersedes already existing " } else { b" supersedes " };
        [b"Error: ", &self.title[..], b" ", &self.first, middle, &self.kind, b" ", &self.second, b"\n"].concat()
    }
}

fn title_of(kind: &[u8]) -> Vec<u8> {
    if kind == b"exception" { b"Exception".to_vec() } else { b"Ban".to_vec() }
}

fn kind_of(title: &[u8]) -> Vec<u8> {
    if title == b"Exception" { b"exception".to_vec() } else { b"ban".to_vec() }
}

fn other_kind(kind: &[u8]) -> Vec<u8> {
    if kind == b"exception" { b"ban".to_vec() } else { b"exception".to_vec() }
}

/// Faults 11, 12 and 16 on a refusal line; `head` is the list's first saved line.
fn spoiled_refusal(text: &[u8], fault: u32, head: Option<&[u8]>) -> Vec<u8> {
    let Some(mut r) = refusal(text) else {
        return text.to_vec();
    };
    match fault {
        // the two refusals swapped: the other form, the same two entries
        11 => {
            r = Refusal {
                title: title_of(&r.kind),
                first: r.second,
                kind: kind_of(&r.title),
                second: r.first,
                new_first: !r.new_first,
            };
        }
        // the list's first entry named as the one in the way
        12 => {
            if let Some(line) = head {
                let words: Vec<&[u8]> = line.trim_ascii_end().split(|&b| b == b' ').collect();
                let kind: Vec<u8> = if words[0] == b"0" { b"ban".to_vec() } else { b"exception".to_vec() };
                let named = [words[1], b"/", words[2]].concat();
                if r.new_first {
                    (r.kind, r.second) = (kind, named);
                } else {
                    (r.title, r.first) = (title_of(&kind), named);
                }
            }
        }
        // the new entry was judged as the other kind; its words are put back
        16 => {
            if r.new_first {
                r.title = title_of(&other_kind(&kind_of(&r.title)));
            } else {
                r.kind = other_kind(&r.kind);
            }
        }
        _ => {}
    }
    r.text()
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
    // Every address the list can hold, by its spelling: the reload's resolver (faults only).
    let mut by_text: HashMap<Vec<u8>, Spelled> =
        resolved.values().flatten().map(|s| (s.text.clone(), s.clone())).collect();

    let mut out = Vec::new();
    let mut lobby = Lobby::new();
    let mut seats: Vec<SeatRow> = Vec::new();
    // The list as last saved (the facts say a ban file is set, so every change is saved).
    let mut file: Vec<u8> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[0] {
            // a session starts with an empty list and the seats it names
            "sequence" => {
                lobby = Lobby::new();
                seats.clear();
                file.clear();
            }
            "seat" => {
                let seat = SeatRow {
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
                };
                if matches!(seat.address.family, Family::V4 | Family::V6) {
                    let spelled = Spelled {
                        address: seat.address,
                        text: seat.text.clone(),
                    };
                    by_text.insert(seat.text.clone(), spelled);
                }
                seats.push(seat);
            }
            "step" => {
                if fault == STUB {
                    continue;
                }
                let (sequence, step) = (words[1], words[2]);
                let name = words[3];
                let argc: usize = words[5].parse().expect("argc");
                let typed: Vec<Vec<u8>> = (0..argc).map(|i| unhex(words[6 + i])).collect();
                let argv = spoiled_argv(name, &typed, fault);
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
                    ban_file: true,
                    seats: &views,
                };
                let argv_refs: Vec<&[u8]> = argv.iter().map(Vec::as_slice).collect();
                let order = spoiled_order(name, &argv, fault);
                let before = file.clone();
                // the delete by number does not see the last entry
                let hidden = (fault == 14
                    && matches!(order, BanOrder::Delete { .. })
                    && argv.len() == 2
                    && !is_address(&argv[1]))
                .then(|| saved_lines(&before).pop())
                .flatten();
                if let Some(last) = &hidden {
                    file.truncate(file.len() - last.len());
                    reload(&mut lobby, &file, &by_text);
                }
                let answer = lobby.bans(order, &argv_refs, &facts, &mut resolve);
                let mut console = answer.console;
                if let Some(BanFile::Write(saved)) = answer.file {
                    file = saved;
                }
                let added = console.iter().any(|line| line.text.starts_with(b"Added "));
                if let Some(last) = hidden {
                    file.extend(last);
                    reload(&mut lobby, &file, &by_text);
                }
                // nothing swept: the old list, and the new entry after it
                if fault == 10 && added && let Some(new) = saved_lines(&file).pop() {
                    file = [before.clone(), new].concat();
                    reload(&mut lobby, &file, &by_text);
                }
                // judged as the other kind, stored as the kind typed
                if fault == 16 && added {
                    let mut lines = saved_lines(&file);
                    if let Some(new) = lines.pop() {
                        lines.push(flipped(&new));
                    }
                    file = lines.concat();
                    reload(&mut lobby, &file, &by_text);
                    for line in &mut console {
                        line.text = if let Some(rest) = line.text.strip_prefix(b"Added ban exception: ") {
                            [&b"Added ban: "[..], rest].concat()
                        } else if let Some(rest) = line.text.strip_prefix(b"Added ban: ") {
                            [&b"Added ban exception: "[..], rest].concat()
                        } else {
                            line.text.clone()
                        };
                    }
                }
                if matches!(fault, 11 | 12 | 16) {
                    let head = saved_lines(&before).into_iter().next();
                    for line in &mut console {
                        line.text = spoiled_refusal(&line.text, fault, head.as_deref());
                    }
                }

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
                // the list seen with its kinds swapped
                if fault == 9 {
                    let swapped: Vec<u8> = saved_lines(&file).iter().flat_map(|l| flipped(l)).collect();
                    reload(&mut lobby, &swapped, &by_text);
                }
                for line in lobby.bans(BanOrder::List, &[b"listbans"], &listing_facts, &mut resolve).console {
                    out.extend(line.text);
                }
                if fault == 9 {
                    reload(&mut lobby, &file, &by_text);
                }
            }
            _ => {}
        }
    }
    out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&out).expect("stdout");
}
