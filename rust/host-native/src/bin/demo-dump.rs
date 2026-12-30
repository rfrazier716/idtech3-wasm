//! Demo file to JSON lines, one per snapshot, for the end-to-end
//! framework (harness/e2e/framework). It reads the demo with the
//! client's own playback parser and prints protocol words only:
//! what a word means belongs to the game plugin reading it.
//!
//!   demo-dump FILE.dm_71
//!
//! Each line: `{"t":server_time,"num":message_num,
//! "player":[words],"entities":[[number,words...],...]}`,
//! then one `{"cs":{"index":"string",...}}` line with the last
//! config strings.

#![forbid(unsafe_code)]

use std::io::Write;
use std::process::ExitCode;

use runtime::{ClientCore, ClientSettings, PakFacts};

fn list(words: impl Iterator<Item = i32>) -> String {
    words.map(|w| w.to_string()).collect::<Vec<_>>().join(",")
}

fn quoted(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(char::from(b)),
            _ => out.push_str(&format!("\\u{b:04x}")),
        }
    }
    out.push('"');
    out
}

fn config_strings(core: &ClientCore) -> String {
    let pairs: Vec<String> = core
        .configstrings
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.is_empty())
        .map(|(i, s)| format!("\"{i}\":{}", quoted(s)))
        .collect();
    format!("{{\"cs\":{{{}}}}}", pairs.join(","))
}

fn main() -> ExitCode {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: demo-dump FILE.dm_71");
        return ExitCode::from(2);
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("demo-dump: {path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let protocol = path
        .rsplit_once(".dm_")
        .and_then(|(_, p)| p.parse().ok())
        .unwrap_or(71);
    let paks = PakFacts::default();
    let mut core = ClientCore::new(ClientSettings::default());
    core.client_init();
    core.start_demo_playback(path.as_bytes(), true, protocol);
    let out = std::io::stdout();
    let mut out = out.lock();
    let mut last = 0;
    let mut at = 0;
    // A record is sequence, length, message; length -1 ends the
    // demo. One record is fed at a time to see every snapshot.
    while let Some(head) = bytes.get(at..at + 8) {
        let len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if len < 0 {
            return match writeln!(out, "{}", config_strings(&core)) {
                Ok(()) => ExitCode::SUCCESS,
                Err(_) => ExitCode::FAILURE,
            };
        }
        let Some(record) = bytes.get(at..at + 8 + len as usize) else {
            break;
        };
        at += record.len();
        core.feed_demo(record, false, 0, &paks);
        let snap = &core.snap;
        if !snap.summary.valid || snap.summary.message_num == last {
            continue;
        }
        last = snap.summary.message_num;
        let entities = snap
            .entities
            .iter()
            .map(|e| format!("[{}]", list(e.iter().map(|w| w.as_i32()))))
            .collect::<Vec<_>>()
            .join(",");
        if writeln!(
            out,
            "{{\"t\":{},\"num\":{},\"player\":[{}],\"entities\":[{}]}}",
            snap.summary.server_time_ms,
            last,
            list(snap.player.iter().map(|w| w.as_i32())),
            entities
        )
        .is_err()
        {
            return ExitCode::FAILURE;
        }
    }
    eprintln!("demo-dump: {path}: truncated");
    ExitCode::FAILURE
}
