//! The Rust arm of the ban file check: the operator's rehash and the saves after it, answered by
//! `server::Lobby` (`lobby.bans`, `lobby.read_bans`). The host here is the file system: it reads
//! the ban file the way the reference's FS stubs do, and keeps what was last written, including
//! the reference's quirk that a write attempt clears it. Both arms read the same stream (check.py).
//!
//! The reference prints the list's count and what it writes. Rust has no read-out of the list
//! but its listing and its saves, so the count is the listing's length and the write is a save:
//! `bandel 203.0.113.250/32` (no such entry) ends in `SV_WriteBans` and changes nothing.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's answer; 1..=FAULTS: that
//! fault is put in; STUB: a lobby that does nothing). `drive --faults` prints FAULTS.

use std::collections::HashMap;
use std::io::Write;

use server::lobby::{BanFacts, BanFile, BanOrder, Lobby, Spelled};
use server::{Address, Family, read_saved_bans};

/// Faults this program can put in (each spoils one input or one output). 9..=12 restore the
/// read classes the pre-M2.4a `faults.c` put in the reader itself (README, "Faults").
const FAULTS: u32 = 12;
/// A lobby that does nothing (the negative test).
const STUB: u32 = 1000;

struct Case {
    seed: usize,
    write_ok: bool,
    name: Vec<u8>,
    file: Option<Vec<u8>>,
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

#[allow(clippy::type_complexity)]
fn parse(text: &str) -> (HashMap<Vec<u8>, Option<Spelled>>, HashMap<usize, Vec<u8>>, Vec<Case>) {
    let mut resolved = HashMap::new();
    let mut seeds = HashMap::new();
    let mut cases = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words.first().copied() {
            Some("res") if words.get(2) == Some(&"none") => {
                resolved.insert(unhex(words[1]), None);
            }
            Some("res") => {
                let mut address = Address {
                    family: match words[3] {
                        "loopback" => Family::Loopback,
                        "v4" => Family::V4,
                        _ => Family::V6,
                    },
                    bytes: [0; 16],
                };
                address.bytes.copy_from_slice(&unhex(words[4]));
                resolved.insert(
                    unhex(words[1]),
                    Some(Spelled {
                        address,
                        text: unhex(words[5]),
                    }),
                );
            }
            Some("seed") => {
                seeds.insert(words[1].parse().expect("seed"), unhex(words[2]));
            }
            Some("case") => cases.push(Case {
                seed: words[3].parse().expect("seed"),
                write_ok: words[5] == "1",
                name: unhex(words[7]),
                file: (words[9] == "1").then(|| unhex(words[11])),
            }),
            _ => {}
        }
    }
    (resolved, seeds, cases)
}

/// What the reference's `show` prints for a buffer: printable bytes as they are, the rest `\xx`.
fn escape(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for &byte in bytes {
        if (32..127).contains(&byte) && byte != b'\\' {
            out.push(byte);
        } else {
            out.extend_from_slice(format!("\\{byte:02x}").as_bytes());
        }
    }
    out
}

/// The ban file as the read sees it, with a fault spoiled in.
fn read_input(file: &[u8], fault: u32, resolved: &HashMap<Vec<u8>, Option<Spelled>>) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = file.split_inclusive(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
    match fault {
        // an unended last line is read as if it ended
        1 => {
            if let Some(last) = lines.last_mut()
                && last.last() != Some(&b'\n')
            {
                last.push(b'\n');
            }
        }
        // the list is capped at 1000 lines
        2 => lines.truncate(1000),
        // the last line is lost
        3 => {
            lines.pop();
        }
        // a subnet written 0 is read as 8
        6 => {
            for line in &mut lines {
                let trimmed = line.strip_suffix(b"\n").unwrap_or(line).to_vec();
                if let Some(space) = trimmed.iter().rposition(|&b| b == b' ')
                    && &trimmed[space + 1..] == b"0"
                {
                    *line = [&trimmed[..space + 1], b"8", b"\n"].concat();
                }
            }
        }
        _ => {}
    }
    let mut file = lines.concat();
    // Faults on what the reader makes of a line, put in as edits to the text it reads, last line
    // first so the earlier lines' places hold.
    if (9..=12).contains(&fault) {
        for line in read_saved_bans(&file.clone()).iter().rev() {
            let kind = line.address.start - 2;
            let end = file[line.address.end + 1..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(file.len(), |i| line.address.end + 1 + i);
            let subnet = line.address.end + 1..end;
            match fault {
                // only '1' is an exception
                9 if !matches!(file[kind], b'0' | b'1') => file[kind] = b'0',
                // no sign: a negative subnet read as positive
                10 => {
                    if let Some(sign) = file[subnet].iter().position(|&b| b == b'-') {
                        file[line.address.end + 1 + sign] = b' ';
                    }
                }
                // the address read from one byte early (the gap byte before it)
                11 => file.insert(line.address.start, file[line.address.start - 1]),
                // an IPv6 subnet repaired as IPv4's (above 32 is the whole address, 32)
                12 if (33..=128).contains(&line.subnet)
                    && resolved
                        .get(&file[line.address.clone()])
                        .is_some_and(|found| found.as_ref().is_some_and(|s| s.address.family == Family::V6)) =>
                {
                    file.splice(subnet, *b"32");
                }
                _ => {}
            }
        }
    }
    file
}

/// The saved file as the reference writes it, with a fault spoiled in.
fn write_output(text: &[u8], fault: u32) -> Vec<u8> {
    match fault {
        // kinds swapped on the way out
        4 => text
            .split_inclusive(|&b| b == b'\n')
            .flat_map(|line| {
                let mut line = line.to_vec();
                if let Some(first) = line.first_mut() {
                    *first = if *first == b'0' { b'1' } else { b'0' };
                }
                line
            })
            .collect(),
        // no newline ends a line
        5 => text.iter().copied().filter(|&b| b != b'\n').collect(),
        // an IPv6 address spelled one digit off
        7 => String::from_utf8_lossy(text).replace("fe80", "fe81").into_bytes(),
        _ => text.to_vec(),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--faults") {
        println!("{FAULTS}");
        return;
    }
    let text = std::fs::read_to_string(&args[1]).expect("stream");
    let fault: u32 = args.get(2).map_or(0, |a| a.parse().expect("fault"));
    let (resolved, seeds, cases) = parse(&text);
    let mut resolve = |text: &[u8]| resolved.get(text).cloned().flatten();

    // The list and the file state carry from case to case, as the reference's globals do.
    let mut lobby = Lobby::new();
    let mut written: Vec<u8> = Vec::new();
    let mut out = Vec::new();
    for case in &cases {
        let loaded = BanFacts {
            running: true,
            ban_file: true,
            seats: &[],
        };
        if fault != STUB {
            // the seed: rehashed from its own file first
            lobby.bans(BanOrder::Rehash, &[b"rehashbans"], &loaded, &mut resolve);
            lobby.read_bans(&seeds[&case.seed], &mut resolve);
        }

        match &case.file {
            Some(file) => {
                out.extend_from_slice(format!("file {}: ", file.len()).as_bytes());
                out.extend(escape(file));
                out.push(b'\n');
            }
            None => out.extend_from_slice(b"no file\n"),
        }

        let facts = BanFacts {
            running: true,
            ban_file: !case.name.is_empty(),
            seats: &[],
        };
        let mut count = 0;
        if fault != STUB {
            // rehashbans: the host reads the file when it opens (the bans.dat of the reference)
            let rehash = lobby.bans(BanOrder::Rehash, &[b"rehashbans"], &facts, &mut resolve);
            if rehash.file == Some(BanFile::Read)
                && case.name == b"bans.dat"
                && let Some(file) = &case.file
            {
                lobby.read_bans(&read_input(file, fault, &resolved), &mut resolve);
            }
            count = lobby
                .bans(BanOrder::List, &[b"listbans"], &facts, &mut resolve)
                .console
                .len();
        }
        if fault == 8 {
            count += 1;
        }
        out.extend_from_slice(format!("count {count}\n").as_bytes());

        if fault != STUB {
            // SV_WriteBans, reached through a bandel that names nothing in the list
            let save = lobby.bans(
                BanOrder::Delete { exception: false },
                &[b"bandel", b"203.0.113.250/32"],
                &facts,
                &mut resolve,
            );
            if let Some(BanFile::Write(saved)) = save.file {
                // an attempt to open the file clears what was written last
                written.clear();
                if case.write_ok && case.name == b"bans.dat" {
                    written = saved;
                }
            }
        }
        let shown = write_output(&written, fault);
        out.extend_from_slice(format!("written {}: ", shown.len()).as_bytes());
        out.extend(escape(&shown));
        out.push(b'\n');
    }
    out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&out).expect("stdout");
}
