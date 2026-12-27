//! Rust arm for the info-listing check (E5 re-root): calls
//! rust/netcode `info::listing` natively, replicating the
//! product printing loop around it (key and value buffers
//! of BIG_INFO_KEY/BIG_INFO_VALUE, each half printed by its
//! own Com_Printf cut at MAXPRINTMSG). Case generation
//! mirrors driver.c exactly (same LCG, same branches) so
//! both arms print identical bytes. Faults 1-8 mirror
//! faults.c at the same boundary (caps, kind, cursor, key
//! and value of one line); fault 9 is the does-nothing
//! library from stub.c (the listing is empty).
//!
//! usage: drive FAULT CASES

use std::io::Write;

const BIG_INFO_STRING: usize = 8192;
const BIG_INFO_KEY: usize = 8192;
const BIG_INFO_VALUE: usize = 8192;
const MAXPRINTMSG: usize = 4096;

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1103515245).wrapping_add(12345);
        self.0 >> 8
    }
}

// A word of `n` letters: mostly plain, some spaces, carets and high bytes.
fn word(rng: &mut Rng, o: &mut Vec<u8>, n: usize) {
    const PLAIN: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.";
    for _ in 0..n {
        let r = rng.next() % 40;
        o.push(if r == 0 {
            b' '
        } else if r == 1 {
            b'^'
        } else if r == 2 {
            (0x80 + rng.next() % 127) as u8
        } else {
            PLAIN[(rng.next() % (PLAIN.len() as u32)) as usize]
        });
    }
}

// Lengths that matter: around the 20-column pad, empty, and long.
fn length(rng: &mut Rng) -> usize {
    match rng.next() % 8 {
        0 => 0,
        1 => 18 + (rng.next() % 5) as usize,
        2 => 1 + (rng.next() % 6) as usize,
        3 => 100 + (rng.next() % 400) as usize,
        4 if rng.next() % 6 == 0 => 4000 + (rng.next() % 2000) as usize,
        _ => 3 + (rng.next() % 15) as usize,
    }
}

fn make(rng: &mut Rng, cap: usize) -> Vec<u8> {
    let mut s: Vec<u8> = Vec::new();
    let mut pairs = (rng.next() % 12) as i32;
    if rng.next() % 4 != 0 {
        s.push(b'\\');
    }
    if rng.next() % 10 == 0 {
        s.push(b'\\');
    }
    loop {
        let was = pairs;
        pairs -= 1;
        if !(was > 0 && s.len() < cap - 2) {
            break;
        }
        let k = length(rng);
        let v = length(rng);
        if s.len() + k + v + 2 >= cap - 1 {
            break;
        }
        word(rng, &mut s, k);
        s.push(b'\\');
        word(rng, &mut s, v);
        if pairs != 0 || rng.next() % 3 == 0 {
            s.push(b'\\');
        }
        if rng.next() % 15 == 0 && s.len() < cap - 1 {
            s.push(b'\\');
        }
    }
    if rng.next() % 4 == 0 {
        let k = length(rng) % 40;
        if s.len() + k < cap - 1 {
            word(rng, &mut s, k);
        }
    }
    s
}

// Copies `part` and `pad` spaces into a buffer of `cap`, cut to fit
// and ended with a zero (the returned bytes carry no zero).
fn give(part: &[u8], pad: usize, cap: usize) -> Vec<u8> {
    let room = cap - 1;
    let mut out: Vec<u8> = part
        .iter()
        .copied()
        .chain(std::iter::repeat_n(b' ', pad))
        .collect();
    out.truncate(room);
    out
}

// The next line of the listing: 0 when over, 1 for a key and its
// value, 2 for a last key with no value. `at` moves past the entry.
fn line(fault: i32, info: &[u8], at: &mut usize, key: &mut Vec<u8>, value: &mut Vec<u8>) -> i32 {
    if fault == 9 {
        return 0;
    }
    let key_cap = if fault == 1 { 21 } else { BIG_INFO_KEY };
    let value_cap = if fault == 2 { 1000 } else { BIG_INFO_VALUE };
    let from = (*at).min(info.len());
    let Some(listed) = netcode::info::listing(&info[from..]).next() else {
        return 0;
    };
    *key = give(listed.key, listed.pad, key_cap);
    *value = give(listed.value.unwrap_or(&[]), 0, value_cap);
    *at = from + listed.rest;
    let mut kind = if listed.value.is_some() { 1 } else { 2 };
    let n = key.len();
    if fault == 3 && kind == 2 {
        kind = 1;
    }
    if fault == 4 && kind == 1 && *at > 40 {
        kind = 0;
    }
    if fault == 5 && n == 20 && key[19] == b' ' {
        key.truncate(19);
    }
    if fault == 6 && kind != 0 && *at < info.len() && info[*at] != 0 {
        *at += 1;
    }
    if fault == 7 && kind == 1 && key[0] == b' ' && n == 20 && key[19] == b' ' && key[1] == b' ' {
        return line(fault, info, at, key, value);
    }
    if fault == 8 && kind == 1 && n > 20 {
        value.clear();
    }
    kind
}

// common.c's Com_Printf formats into a MAXPRINTMSG buffer, so each
// call is cut there (4095 bytes and the zero). High bytes print as
// \xNN escapes, as in driver.c, so node cannot mangle the C arm's
// stdout; keys and values hold no backslash, so it is one to one.
fn print_half(out: &mut impl Write, part: &[u8], tail: &[u8]) {
    let mut msg: Vec<u8> = part.iter().chain(tail.iter()).copied().collect();
    msg.truncate(MAXPRINTMSG - 1);
    for b in msg {
        if b >= 0x80 {
            write!(out, "\\x{b:02x}").unwrap();
        } else {
            out.write_all(&[b]).unwrap();
        }
    }
}

fn info_print(fault: i32, info: &[u8], out: &mut impl Write) {
    let (mut at, mut key, mut value) = (0usize, Vec::new(), Vec::new());
    loop {
        let kind = line(fault, info, &mut at, &mut key, &mut value);
        if kind == 0 {
            break;
        }
        print_half(out, &key, b" ");
        if kind == 2 {
            out.write_all(b"MISSING VALUE\n").unwrap();
            return;
        }
        print_half(out, &value, b"\n");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(4000);
    let fixed: &[&[u8]] = &[
        b"",
        b"\\",
        b"\\\\",
        b"a",
        b"\\a",
        b"\\a\\",
        b"a\\b",
        b"\\a\\b\\",
        b"\\a\\b\\\\",
        b"\\\\a\\b",
        b"\\a\\b\\c",
        b"\\abcdefghijklmnopqrst\\v",
        b"\\abcdefghijklmnopqrs\\v",
        b"\\\\\\\\\\",
    ];
    let stdout = std::io::stdout();
    let mut out = std::io::BufWriter::new(stdout.lock());
    for (i, s) in fixed.iter().enumerate() {
        writeln!(out, "== {i}").unwrap();
        info_print(fault, s, &mut out);
    }
    let mut rng = Rng(1);
    for i in 0..cases {
        let cap = if rng.next() % 3 != 0 {
            1024
        } else {
            BIG_INFO_STRING
        };
        let s = make(&mut rng, cap);
        writeln!(out, "== case {i}").unwrap();
        info_print(fault, &s, &mut out);
    }
    writeln!(out, "done").unwrap();
}
