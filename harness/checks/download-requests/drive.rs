//! The Rust arm of the download requests check: the first download
//! round for a name a client asked for, settled through
//! `server::Server`'s download round (`begin_download`,
//! `download_open_step`, a fake open, `settle_download_open`, one
//! `write_download_block`) as the host settles it, including the
//! `beginning` console line the host prints when its open settles.
//! Both arms read the same stream (check.py) and print the return, the
//! seat fields it leaves and the console/message log. The composed
//! message is decoded with `netcode`'s reader; the leading
//! `lastClientCommand` long and trailing `svc_EOF` are the send
//! wrapper's, outside the reference call, so they are not logged.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's
//! answer; 1..=FAULTS: that fault is put in; STUB: a domain that does
//! nothing). `drive --faults` prints FAULTS.

use std::io::Write;

use netcode::{Framing, Reader, TextEnd};
use server::{
    DownloadOpen, DownloadPolicy, DownloadWrite, Paks, SeatEffect, SeatState, Server,
};

/// Faults this program can put in: the eight classes the pre-M3.5
/// `faults.c` spoiled through the binder, plus two print spoils
/// (README, "Faults").
const FAULTS: u32 = 10;
/// A domain that does nothing (the negative test): no return, the
/// name left, zeroes elsewhere, no log, as the old stub judge that
/// allowed everything never reached.
const STUB: u32 = 1000;
/// `DLF_ENABLE` / `DLF_NO_UDP` (qcommon.h).
const ENABLE: i32 = 1;
const NO_UDP: i32 = 4;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

/// The console log lines for effects, as the driver's `Com_Printf`
/// stand-in logs them; developer lines are silent there.
fn console_log(effects: &[SeatEffect], fault: u32) -> Vec<u8> {
    let mut log = Vec::new();
    for effect in effects {
        if let SeatEffect::Console(line) = effect {
            if line.developer {
                continue;
            }
            let mut text = line.text.clone();
            if fault == 8 {
                // Console line cut: the suffix after the
                // `clientDownload: 1 : ` prefix cut to 7 bytes,
                // as the old consoleCap = 8 cut it.
                let prefix = b"clientDownload: 1 : ".len();
                text.truncate(prefix + 7);
            }
            log.extend_from_slice(b"print[");
            log.extend_from_slice(&text);
            log.extend_from_slice(b"]\n");
        }
    }
    log
}

/// The message log lines, decoded from the composed message the way
/// the driver's `MSG_Write*` stand-ins log the reference's calls.
fn message_log(message: &[u8], fault: u32) -> Vec<u8> {
    let mut reader = Reader {
        data: message,
        framing: Framing::Compressed,
        bit: 0,
        position: 0,
    };
    let _last_client_command = reader.long();
    let mut log = Vec::new();
    let svc = reader.byte().expect("svc byte");
    log.extend_from_slice(format!("byte {svc}\n").as_bytes());
    let block = reader.short().expect("block");
    log.extend_from_slice(format!("short {block}\n").as_bytes());
    let size = reader.long().expect("size");
    // Refusal size printed 0 (fault 9).
    let printed = if fault == 9 && size == -1 { 0 } else { size };
    log.extend_from_slice(format!("long {printed}\n").as_bytes());
    if size == -1 {
        let mut text: Vec<u8> = reader.text(TextEnd::Terminator).collect();
        if fault == 7 {
            // Team Arena worded as id.
            let ta = b"Cannot autodownload Team Arena file ";
            if text.starts_with(ta) {
                let rest = text[ta.len()..].to_vec();
                let suffix = b"\nThe Team Arena mission pack can be found in your local game store.";
                let rest = rest.strip_suffix(suffix).unwrap_or(&rest);
                text = b"Cannot autodownload id pk3 file ".to_vec();
                text.extend_from_slice(rest);
            }
        }
        log.extend_from_slice(b"string[");
        log.extend_from_slice(&text);
        log.extend_from_slice(b"]\n");
    } else {
        let block_size = reader.short().expect("block size");
        log.extend_from_slice(format!("short {block_size}\n").as_bytes());
        if block_size > 0 {
            log.extend_from_slice(format!("data {block_size}\n").as_bytes());
        }
    }
    log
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
    for (index, line) in stream.lines().enumerate() {
        let fields: Vec<&str> = line.split(' ').collect();
        assert_eq!(fields[0], "case");
        let allow: i32 = fields[1].parse().expect("allow");
        let pure = fields[2] != "0";
        let name = unhex(fields[3]);
        let referenced = unhex(fields[4]);

        if fault == STUB {
            let cut = &name[..name.len().min(63)];
            let header = format!("{index}: name[{}] allow={allow} pure={} ret=0 left[{}] handle=0 size=0 count=0 opened=0 closed=0 cur=0 eof=0\n",
                String::from_utf8_lossy(&name), i32::from(pure),
                String::from_utf8_lossy(cut)).into_bytes();
            out.write_all(&splice(&header, &name, cut)).unwrap();
            continue;
        }

        let mut server = Server::new();
        server.resize(2, 0);
        server.seats_mut()[1].state = SeatState::Active;
        server.begin_download(1, &name);
        let policy = DownloadPolicy {
            // the referenced list ignored
            referenced: if fault == 5 { &[] } else { &referenced },
            allow: match fault {
                1 => allow | ENABLE,  // the switch ignored
                4 => allow & !NO_UDP, // the UDP limit ignored
                _ => allow,
            },
            // wrong advice when disabled
            pure: if fault == 6 { !pure } else { pure },
            game: Paks {
                dir: b"baseq3",
                // pak8 downloadable
                count: if fault == 3 { 8 } else { 9 },
            },
            // Team Arena paks downloadable
            mission: if fault == 2 {
                None
            } else {
                Some(Paks {
                    dir: b"missionpack",
                    count: 4,
                })
            },
        };
        let mut opened = 0;
        let mut missing = false;
        let mut log: Vec<u8> = Vec::new();
        let ret;
        match server.download_open_step(1, &policy) {
            DownloadOpen::Refused { effects, message } => {
                ret = 1;
                log.extend(console_log(&effects, fault));
                log.extend(message_log(&message, fault));
            }
            DownloadOpen::Open { name: open_name } => {
                opened += 1;
                let exists = open_name
                    .windows(6)
                    .any(|window| window == b"exists");
                let settled = if exists {
                    server.settle_download_open(1, Some((5, 3000)), policy.pure)
                } else {
                    missing = true;
                    server.settle_download_open(1, None, policy.pure)
                };
                match settled {
                    DownloadOpen::Refused { effects, message } => {
                        ret = 1;
                        log.extend(console_log(&effects, fault));
                        log.extend(message_log(&message, fault));
                    }
                    DownloadOpen::Ready => {
                        if fault != 10 {
                            // The beginning line the host prints
                            // when its open settles; fault 10
                            // loses it.
                            log.extend_from_slice(b"print[clientDownload: 1 : beginning \"");
                            log.extend_from_slice(&open_name);
                            log.extend_from_slice(b"\"\n]\n");
                        }
                        let mut read = |_handle: u32, buffer: &mut [u8]| {
                            buffer.fill(7);
                            buffer.len() as i32
                        };
                        match server.write_download_block(1, 5000, &mut read) {
                            DownloadWrite::Block { message, .. } => {
                                ret = 1;
                                log.extend(message_log(&message, fault));
                            }
                            DownloadWrite::Idle { .. } => ret = 0,
                        }
                    }
                    DownloadOpen::Open { .. } => unreachable!("settle never reopens"),
                }
            }
            DownloadOpen::Ready => ret = 0,
        }
        let download = &server.seats()[1].download;
        // The reference assigns the open's return to downloadSize,
        // so a missing file leaves size -1 in its header; the
        // domain seat keeps 0 (the name is cleared either way).
        let size = if missing { -1 } else { download.size };
        let mut header = format!(
            "{index}: name[{}] allow={allow} pure={} ret={ret} left[{}] handle={} size={size} count={} opened={opened} closed=0 cur={} eof={}\n",
            String::from_utf8_lossy(&name),
            i32::from(pure),
            String::from_utf8_lossy(&download.name),
            download.handle.unwrap_or(0),
            download.count,
            download.current_block,
            i32::from(download.eof),
        )
        .into_bytes();
        // Names may carry bytes lossy conversion would change;
        // splice the raw name and left name back in.
        header = splice(&header, &name, &download.name);
        out.write_all(&header).unwrap();
        out.write_all(&log).unwrap();
    }
    writeln!(out, "done").unwrap();
}

/// Replaces the lossy name renderings in `header` with the raw
/// bytes. The header is `name[<name>] allow=... left[<left>] ...`;
/// the name itself contains no `] allow=` (generated names are
/// paths), so the first marker splits it.
fn splice(header: &[u8], name: &[u8], left: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(header).into_owned();
    let (before_name, rest) = text.split_once("name[").expect("name marker");
    let (_lossy_name, rest) = rest.split_once("] allow=").expect("allow marker");
    let (middle, rest) = rest.split_once("left[").expect("left marker");
    let (_lossy_left, after) = rest.split_once("] handle=").expect("handle marker");
    let mut out = Vec::new();
    out.extend_from_slice(before_name.as_bytes());
    out.extend_from_slice(b"name[");
    out.extend_from_slice(name);
    out.extend_from_slice(b"] allow=");
    out.extend_from_slice(middle.as_bytes());
    out.extend_from_slice(b"left[");
    out.extend_from_slice(left);
    out.extend_from_slice(b"] handle=");
    out.extend_from_slice(after.as_bytes());
    out
}
