//! Real-demo replay through the Rust client (M6.2 acceptance evidence).
//!
//! Feeds demo files from the asset pack through
//! `ClientCore::feed_demo` record by record and prints the
//! observable client state: message/snapshot/server-command counts,
//! configstrings, clientNum, mapname, and the final snapshot.
//! The snapshot total is the number to compare against the
//! snapshot-codec check's C-driver total over the same demos
//! (`harness/checks/snapshot-codec`), which decodes every demo
//! message with C `msg.c`/`huffman.c` and counts snapshots
//! independently of `rust/client`.
//!
//! Usage: cargo run -p idt3-client --example demo_replay -- DEMO...
//! Demo files are not in the repo; extract them from the pack
//! (dist/baseoa/*.pk3, demos/*.dm_*) wherever the pack lives.

use client::{ClientCore, Effect, PakFacts};

fn fnv(bytes: &[u8], mut hash: u64) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

/// Self-consistent host pak facts: the demo host supplies the FS
/// pure report in the product; here the report is computed from
/// the facts so `cp` queueing at downloads-complete judges clean,
/// exactly as a host with these paks loaded would supply.
fn host_paks() -> PakFacts {
    let mut paks = PakFacts {
        referenced_names: vec![b"baseoa/pak0".to_vec()],
        referenced_checksums: b"111 ".to_vec(),
        base_dir: b"baseq3".to_vec(),
        base_paks: 9,
        mission_dir: Some(b"missionpack".to_vec()),
        mission_paks: 4,
        cgame_pure_checksum: Some(111),
        ui_pure_checksum: Some(222),
        general_pure_checksums: vec![111, 222],
        ..PakFacts::default()
    };
    paks.referenced_pure_report = ClientCore::expected_pure_report(&paks).unwrap();
    paks
}

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    assert!(!paths.is_empty(), "usage: demo_replay DEMO...");
    let paks = host_paks();
    let (mut total_messages, mut total_snapshots, mut total_commands) = (0u64, 0u64, 0u64);
    for path in &paths {
        let bytes = std::fs::read(path).expect("read demo");
        let name = std::path::Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let protocol: i32 = name
            .rsplit(".dm_")
            .next()
            .and_then(|ext| ext.parse().ok())
            .unwrap_or(71);
        let mut core = ClientCore::default();
        core.settings.shownet = 2;
        let start = core.start_demo_playback(name.as_bytes(), true, protocol);
        assert!(
            !start
                .effects
                .iter()
                .any(|e| matches!(e, Effect::Error { .. })),
            "{name}: start errors {:?}",
            start.effects
        );
        // Independent record framing count, then feed record by
        // record so state is observable after every message.
        let (mut messages, mut snapshots, mut invalid_deltas) = (0u64, 0u64, 0u64);
        let (mut gamestates, mut commands, mut errors) = (0u64, 0u64, Vec::new());
        let (mut first_seq, mut last_seq) = (None, 0i32);
        let mut offset = 0usize;
        while offset + 8 <= bytes.len() {
            let seq = i32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            let len = i32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
            if len == -1 {
                break;
            }
            assert!(
                len >= 0 && offset + 8 + len as usize <= bytes.len(),
                "{name}: bad record"
            );
            let record = &bytes[offset..offset + 8 + len as usize];
            offset += 8 + len as usize;
            messages += 1;
            first_seq.get_or_insert(seq);
            last_seq = seq;
            let before_snap = core.snap.summary.message_num;
            let effects = core.feed_demo(record, false, seq * 50, &paks);
            for effect in &effects.effects {
                match effect {
                    Effect::Console { line, .. } => {
                        let line = String::from_utf8_lossy(line);
                        if line.contains("svc_snapshot") {
                            snapshots += 1;
                        } else if line.contains("svc_gamestate") {
                            gamestates += 1;
                        } else if line.contains("svc_serverCommand") {
                            commands += 1;
                        } else if line.contains("Delta frame too old")
                            || line.contains("Delta from invalid")
                        {
                            invalid_deltas += 1;
                        }
                    }
                    Effect::Error { code: 1, reason } => {
                        errors.push(String::from_utf8_lossy(reason).into_owned())
                    }
                    _ => {}
                }
            }
            let _ = before_snap;
        }
        // Capture final state before the EOF feed: demo completion
        // clears parse state, as CL_DemoCompleted drops to menu.
        let final_command_seq = core.server_command_sequence;
        let final_client_num = core.client_num;
        let final_mapname = String::from_utf8_lossy(&core.mapname).into_owned();
        let final_snap_time = core.snap.summary.server_time_ms;
        let final_snap_valid = core.snap.summary.valid;
        let final_entities = core.snap.entities.len();
        let nonempty_cs = core
            .configstrings
            .iter()
            .filter(|cs| !cs.is_empty())
            .count();
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for cs in &core.configstrings {
            hash = fnv(cs, hash);
            hash = fnv(&[0xff], hash);
        }
        for word in &core.snap.player {
            hash = fnv(&word.as_i32().to_le_bytes(), hash);
        }
        for entity in &core.snap.entities {
            for word in entity {
                hash = fnv(&word.as_i32().to_le_bytes(), hash);
            }
        }
        let tail = core.feed_demo(&[], true, last_seq * 50, &paks);
        for effect in &tail.effects {
            if let Effect::Error { code: 1, reason } = effect {
                errors.push(String::from_utf8_lossy(reason).into_owned());
            }
        }
        println!(
            "{name}: messages={messages} seq={}..={last_seq} gamestates={gamestates} \
             snapshots={snapshots} invalid_deltas={invalid_deltas} \
             server_commands={commands} final_command_seq={} client_num={} \
             mapname={} configstrings_nonempty={nonempty_cs} \
             final_snap_time={} final_snap_valid={} final_entities={} \
             state_hash={hash:016x} errors={errors:?}",
            first_seq.unwrap_or(0),
            final_command_seq,
            final_client_num,
            final_mapname,
            final_snap_time,
            final_snap_valid,
            final_entities,
        );
        total_messages += messages;
        total_snapshots += snapshots;
        total_commands += commands;
    }
    println!(
        "total: {total_snapshots} snapshots, {total_messages} messages, \
         {total_commands} server commands, {} demos",
        paths.len()
    );
}
