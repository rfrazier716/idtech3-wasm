//! Reads the output of `harness/checks/token-parse/driver.c` on stdin and
//! checks `formats::tokens::next` against it. `--fault N` breaks the Rust side
//! on purpose and `--stub` makes it do nothing, to show the check notices.
use std::io::{self, BufRead};

use formats::tokens::{Lines, MAX_TOKEN, Text, next};

struct Bytes<'a>(&'a [u8], u32);

impl Text for Bytes<'_> {
    fn byte(&self, at: usize) -> u8 {
        let b = self.0.get(at).copied().unwrap_or(0);
        match self.1 {
            2 if b >= 0x80 => b' ',
            3 if b == b'*' => b'x',
            _ => b,
        }
    }
}

fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: u32 = args
        .iter()
        .skip_while(|a| *a != "--fault")
        .nth(1)
        .map_or(0, |n| n.parse().unwrap());
    let stub = args.iter().any(|a| a == "--stub");
    let (mut calls, mut wrong, mut texts) = (0u32, 0u32, 0u32);
    let (mut text, mut lines, mut at) = (Vec::new(), Lines::start(), Some(0usize));
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let w: Vec<&str> = line.split_whitespace().collect();
        if w[0] == "t" {
            texts += 1;
            lines = Lines {
                read: w[1].parse().unwrap(),
                token: 0,
            };
            text = unhex(w[2]);
            at = Some(0);
            continue;
        }
        let breaks = w[1] == "1";
        let (want_token, want_at) = (unhex(w[2]), w[3].parse::<i64>().unwrap());
        let (want_read, want_line) = (w[4].parse::<i32>().unwrap(), w[5].parse::<i32>().unwrap());
        let mut out = [0u8; MAX_TOKEN];
        let mut next_at = None;
        if !stub {
            next_at = next(
                &Bytes(&text, fault),
                at.unwrap(),
                breaks || fault == 1,
                &mut lines,
                &mut out,
            );
        }
        let n = out.iter().position(|&b| b == 0).unwrap();
        let mut token = out[..n].to_vec();
        if fault == 4 && token.len() >= 1023 {
            token.truncate(1000);
        }
        if fault == 5 && lines.token != 0 {
            lines.token = lines.read;
        }
        if fault == 6 && next_at.is_some_and(|a| a > text.len()) {
            next_at = Some(text.len());
        }
        let got_at = next_at.map_or(-1, |a| a as i64);
        calls += 1;
        if token != want_token
            || got_at != want_at
            || lines.read != want_read
            || lines.token != want_line
        {
            wrong += 1;
            if wrong < 4 {
                eprintln!(
                    "call {calls}: want {want_token:?} {want_at} {want_read} {want_line}, got {token:?} {got_at} {} {}",
                    lines.read, lines.token
                );
            }
        }
        at = next_at;
    }
    println!("{texts} texts, {calls} calls, {wrong} differences");
    if wrong > 0 || calls == 0 {
        std::process::exit(1);
    }
}
