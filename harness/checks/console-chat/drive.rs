//! The Rust arm of the console chat check: the operator's
//! `say`, `tell` and `sayto` composed by
//! `server::Server::operator_command` over generated seats.
//! Both arms read the same stream (check.py) and print the
//! console and the commands sent, seat by seat, byte for
//! byte. A broadcast post expands to every seat under the
//! limit in order, as `SV_SendServerCommand` sends it.
//!
//! usage: drive STREAM [FAULT]     (FAULT 0 or absent: the
//! product's answer; 1..=FAULTS: that fault is put in;
//! STUB: a domain that does nothing). `drive --faults`
//! prints FAULTS.

use std::io::Write;

use formats::words::Tokens;
use server::{Chat, OperatorEffect, OperatorFacts, SeatState, Server};

/// Faults this program can put in: the eight classes the
/// pre-M3.9a `faults.c` spoiled through the binder, plus
/// two composition spoils (README, "Faults").
const FAULTS: u32 = 10;
/// A domain that does nothing (the negative test): no text,
/// nobody named, as the old stub library answered.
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
    let mut lines = stream.lines();
    let mut out = std::io::stdout().lock();
    let mut index = 0;
    while let Some(head) = lines.next() {
        let fields: Vec<&str> = head.split(' ').collect();
        assert_eq!(fields[0], "case");
        let running = fields[1] != "0";
        let seat_limit: usize = fields[2].parse().expect("maxclients");
        let argc: usize = fields[3].parse().expect("argc");
        let command: usize = fields[4].parse().expect("command");
        let argv1 = unhex(fields[5]);
        let mut args_text = unhex(fields[6]);
        let mut rest_text = unhex(fields[7]);
        let mut server = Server::new();
        server.resize(16, 0);
        for seat in 0..16 {
            let line = lines.next().expect("seat line");
            let fields: Vec<&str> = line.split(' ').collect();
            assert_eq!(fields[0], "seat");
            let slot = &mut server.seats_mut()[seat];
            slot.state = if fields[1] == "0" {
                SeatState::Free
            } else {
                SeatState::Active
            };
            slot.name = unhex(fields[2]);
            if fault == 6 && command == 2 && slot.state == SeatState::Free {
                // Empty seats named: sayto sees them occupied.
                slot.state = SeatState::Active;
            }
        }
        writeln!(out, "{index}:").unwrap();
        index += 1;
        if fault == STUB {
            continue;
        }
        if fault == 1 {
            // The quote dropped, the last byte kept.
            for words in [&mut args_text, &mut rest_text] {
                if words.first() == Some(&b'"') {
                    words.remove(0);
                }
            }
        }
        let name: &[u8] = [b"say".as_slice(), b"tell", b"sayto"][command];
        let words: Vec<&[u8]> = match (command, argc) {
            (0, 0 | 1) => vec![name],
            (0, _) => vec![name, &args_text],
            (_, 0 | 1) => vec![name],
            (_, 2) => vec![name, &argv1],
            _ => vec![name, &argv1, &rest_text],
        };
        let limit = if fault == 5 && command == 2 {
            seat_limit.saturating_sub(1)
        } else {
            seat_limit
        };
        let facts = OperatorFacts {
            running,
            map_name: &[],
            seat_limit: limit,
            scores: &[],
            addresses: &[],
            serverinfo: &[],
            systeminfo: &[],
        };
        let outcome = server
            .operator_command(&Tokens::from_words(&words), &facts)
            .expect("chat is ours");
        let mut effects = outcome.effects;
        // Fault 8: no such player becomes the first seat; the
        // miss line is replaced by the chat itself.
        if fault == 8
            && command == 2
            && effects.iter().any(|effect| {
                matches!(effect, OperatorEffect::Print(line)
                    if line.text.starts_with(b"No such player name: "))
            })
        {
            let mut line = Vec::new();
            server::console_line(Chat::Named, &rest_text, &mut line);
            let mut printed = line.clone();
            printed.push(b'\n');
            let mut post = b"chat \"".to_vec();
            post.extend_from_slice(&line);
            post.push(b'"');
            effects = vec![
                OperatorEffect::Print(server::lobby::Line {
                    developer: false,
                    text: printed,
                }),
                OperatorEffect::Post {
                    seat: Some(0),
                    command: post,
                },
            ];
        }
        let mut posted = false;
        let mut printed_line: Option<Vec<u8>> = None;
        for effect in effects {
            match effect {
                OperatorEffect::Print(mut line) => {
                    if fault == 2 {
                        swap_prefix(&mut line.text, b"console_tell: ", b"console: ");
                    }
                    if fault == 3 {
                        swap_prefix(&mut line.text, b"console_sayto: ", b"console_tell: ");
                    }
                    if fault == 4 && is_chat_line(&line.text) {
                        cut_line(&mut line.text);
                    }
                    if is_chat_line(&line.text) {
                        printed_line = Some(line.text[..line.text.len() - 1].to_vec());
                    }
                    out.write_all(&line.text).unwrap();
                }
                OperatorEffect::Post {
                    seat,
                    command: mut text,
                } => {
                    posted = true;
                    if fault == 2 {
                        swap_prefix(&mut text, b"chat \"console_tell: ", b"chat \"console: ");
                    }
                    if fault == 3 {
                        swap_prefix(
                            &mut text,
                            b"chat \"console_sayto: ",
                            b"chat \"console_tell: ",
                        );
                    }
                    if fault == 4 {
                        // The posted line cut at 60 bytes.
                        let inner = text.len() - 7;
                        if inner > 60 {
                            text.truncate(6 + 60);
                            text.push(b'"');
                        }
                    }
                    let seat = if fault == 7 && command == 2 {
                        seat.map(|seat| if seat > 0 { seat + 1 } else { seat })
                    } else {
                        seat
                    };
                    match seat {
                        Some(seat) => {
                            write!(out, "to {seat}: ").unwrap();
                            out.write_all(&text).unwrap();
                            writeln!(out).unwrap();
                        }
                        None => {
                            // Broadcast: every seat under the
                            // limit in order.
                            let seats = seat_limit.min(16);
                            let seats = if fault == 10 { seats.min(1) } else { seats };
                            for seat in 0..seats {
                                write!(out, "to {seat}: ").unwrap();
                                out.write_all(&text).unwrap();
                                writeln!(out).unwrap();
                            }
                        }
                    }
                }
                OperatorEffect::KillServer => panic!("chat never kills the server"),
            }
        }
        if fault == 9 && !posted {
            // Oversize chat posted: the refusal skipped, the
            // composed command goes out whole.
            if let Some(line) = printed_line {
                let mut command = b"chat \"".to_vec();
                command.extend_from_slice(&line);
                command.push(b'"');
                if command.len() > 1022 {
                    for seat in 0..seat_limit.min(16) {
                        write!(out, "to {seat}: ").unwrap();
                        out.write_all(&command).unwrap();
                        writeln!(out).unwrap();
                    }
                }
            }
        }
    }
    writeln!(out, "done").unwrap();
}

fn is_chat_line(text: &[u8]) -> bool {
    text.starts_with(b"console: ")
        || text.starts_with(b"console_tell: ")
        || text.starts_with(b"console_sayto: ")
}

fn swap_prefix(text: &mut Vec<u8>, from: &[u8], to: &[u8]) {
    if text.starts_with(from) {
        text.splice(..from.len(), to.iter().copied());
    }
}

fn cut_line(text: &mut Vec<u8>) {
    // The spoken line cut at 60 bytes, newline kept.
    if text.len() > 61 {
        text.truncate(60);
        text.push(b'\n');
    }
}
