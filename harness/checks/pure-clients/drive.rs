//! The Rust arm of the pure clients check: a client's `cp` report settled
//! through `server::Server::verify_paks` on a primed seat, as the host
//! settles it (not pure is the early return, never judged). Both arms read
//! the same stream (check.py) and print what happens to the client.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the product's
//! answer; 1..=FAULTS: that fault is put in; STUB: a domain that does
//! nothing). `drive --faults` prints FAULTS.

use std::io::Write;

use server::{Expectation, SeatEffect, SeatState, Server, UcmdStep};

/// Faults this program can put in: the six classes the pre-M3.5
/// `faults.c` spoiled through the binder, plus two print spoils
/// (README, "Faults").
const FAULTS: u32 = 8;
/// A domain that does nothing (the negative test): every report reads
/// as stale, as the old stub library answered.
const STUB: u32 = 1000;

fn unhex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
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
        let number = |at: usize| fields[at].parse::<i32>().expect("number");
        let pure = number(1) != 0;
        let feed = number(2);
        let feed_server_id = number(3);
        let in_pak = [number(4) != 0, number(6) != 0];
        let pak_sum = [number(5), number(7)];
        let loaded = unhex(fields[8]);
        let report = unhex(fields[9]);

        if fault == STUB {
            // Nothing is judged; the seat is untouched and the
            // report reads as stale when the server is pure.
            writeln!(
                out,
                "{index}: gotCP=0 pure=7 snap=1234 state=3 sent=0 dropped=0 ignored={}",
                i32::from(pure)
            )
            .unwrap();
            continue;
        }

        let mut server = Server::new();
        server.resize(2, 0);
        {
            let slot = &mut server.seats_mut()[1];
            slot.state = SeatState::Primed;
            slot.name = b"player".to_vec();
            slot.purity.authentic = 7;
            slot.timing.last_snapshot_at = 1234;
        }
        let mut sent = 0;
        let mut dropped = 0;
        let mut ignored = 0;
        if pure {
            // The words after the command name, split as the
            // driver's tokenizer splits plain words.
            let mut words: Vec<&[u8]> = report
                .split(|&c| c <= b' ')
                .filter(|word| !word.is_empty())
                .skip(1)
                .collect();
            if fault == 5 && words.len() > 4 {
                words.pop(); // closing count lost
            }
            let game = match fault {
                // game outside a pk3 accepted
                2 => Some((pak_sum[0], pak_sum[1])),
                // cgame and ui swapped
                6 if in_pak[0] && in_pak[1] => Some((pak_sum[1], pak_sum[0])),
                _ if in_pak[0] && in_pak[1] => Some((pak_sum[0], pak_sum[1])),
                _ => None,
            };
            let expected = Expectation {
                game,
                // the server's pk3 list ignored
                loaded: if fault == 3 { &[] } else { &loaded },
                // wrong feed
                feed: if fault == 4 { feed ^ 1 } else { feed },
                // stale reports judged
                feed_server_id: if fault == 1 {
                    i32::MIN
                } else {
                    feed_server_id
                },
            };
            let step = server.verify_paks(1, &words, &expected);
            let effects = match &step {
                UcmdStep::Done { effects }
                | UcmdStep::Drop { effects, .. }
                | UcmdStep::ResendGamestate { effects } => effects,
            };
            for effect in effects {
                match effect {
                    SeatEffect::SnapshotNow { .. } => sent += 1,
                    SeatEffect::Console(line) if line.developer => ignored += 1,
                    _ => {}
                }
            }
            dropped = i32::from(matches!(step, UcmdStep::Drop { .. }));
        }
        let slot = &server.seats()[1];
        let mut pure_authentic = slot.purity.authentic;
        if fault == 7 && slot.purity.got_cp {
            pure_authentic ^= 1; // verdict inverted on print
        }
        if fault == 8 && pure {
            ignored ^= 1; // stale line miscounted
        }
        writeln!(
            out,
            "{index}: gotCP={} pure={} snap={} state={} sent={} dropped={} ignored={}",
            i32::from(slot.purity.got_cp),
            pure_authentic,
            slot.timing.last_snapshot_at,
            slot.state as i32,
            sent,
            dropped,
            ignored,
        )
        .unwrap();
    }
    writeln!(out, "done").unwrap();
}
