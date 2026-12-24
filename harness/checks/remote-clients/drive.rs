//! Remote clients drive (M5.3 scaffold).
//!
//! Executor fill: dedicated-mode `runtime::ServerHost` over a fake
//! engine/game, four remote scripted protocol clients plus one
//! listen/local client, virtual clock, seeded impairment over the
//! in-memory transport contract, deterministic ledger lines.
//!
//! Output contract with check.py:
//! - `leg-pass <name>` for each required leg that passes.
//! - Exactly the two named `known-failure ...` signatures for the M6.1
//!   punch items until they are fixed.
//! - `leg-fail <name> <detail>` for any other failure.
//! - Final line `done`.
//!
//! Modes: `run`, `run --fault <name>`, `stub`.

/// Required outcome legs. Names are binding with check.py.
const REQUIRED_LEGS: &[&str] = &[
    "dedicated-no-local",
    "listen-local",
    "connect",
    "gamestate",
    "snapshots",
    "usercmds",
    "rates",
    "packet-duplication",
    "fragments-impairment",
    "reliable-overflow",
    "timeout",
    "reconnect",
    "pure-refusal",
    "download-refusal",
    "rcon",
];

/// Faults check.py requires --negative-test to catch.
const FAULTS: &[&str] = &[
    "sequencing",
    "fragments",
    "reliable",
    "rate",
    "timeout",
    "reconnect",
    "pure",
    "download",
    "rcon",
    "client-redirect-signature",
    "packet-external-paks-signature",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("stub") => {
            // Do-nothing stand-in: no legs pass, no known failures named.
            println!("done");
        }
        Some("run") => {
            let fault = match args.get(1).map(String::as_str) {
                None => None,
                Some("--fault") => args.get(2).map(String::as_str),
                Some(other) => {
                    eprintln!("unknown argument: {other}");
                    std::process::exit(2);
                }
            };
            if let Some(fault) = fault
                && !FAULTS.contains(&fault)
            {
                eprintln!("unknown fault: {fault}");
                std::process::exit(2);
            }
            run(fault);
            println!("done");
        }
        _ => {
            eprintln!("usage: drive run [--fault NAME] | drive stub");
            std::process::exit(2);
        }
    }
}

fn run(fault: Option<&str>) {
    let _ = (REQUIRED_LEGS, fault);
    todo!("M5.3 executor: remote clients scenario family")
}
