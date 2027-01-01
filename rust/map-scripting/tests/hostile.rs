//! Hostile input (both slices): every input is accepted without
//! panicking, and work stays bounded.

//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

use common::{COMPANION, ent, game_registry};
use map_scripting::json::JsonLimits;
use map_scripting::{AuthoredScript, EntityBinding, LoadPolicy, MapScripting, RuntimeLimits};

struct Seeded(u32);
impl Seeded {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0 >> 16
    }
    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[(self.next() as usize) % items.len()]
    }
}

#[test]
fn hostile_companions_never_panic() {
    let registry = game_registry();
    let mut rng = Seeded(0x5eed);
    // Mutations of the valid companion.
    for _ in 0..2_000 {
        let mut doc = COMPANION.to_vec();
        for _ in 0..1 + rng.next() % 4 {
            let at = (rng.next() as usize) % doc.len();
            doc[at] = (rng.next() % 256) as u8;
        }
        let mut script = AuthoredScript::new();
        if script.add_companion(&doc, JsonLimits::DEFAULT).is_ok() {
            for policy in [LoadPolicy::Strict, LoadPolicy::Lenient] {
                let _ = MapScripting::load(&registry, &script, policy, RuntimeLimits::DEFAULT);
            }
        }
    }
    // Random JSON-shaped documents from hostile pieces.
    let names = [
        "stage",
        "flags",
        "s",
        "",
        "x",
        "gate_opened",
        "use",
        "ping",
        "nope",
    ];
    let values = [
        "0",
        "-1",
        "2147483647",
        "-2147483648",
        "1e39",
        "0.5",
        "true",
        "null",
        "\"stage\"",
        "\"\"",
        "[1,2]",
        "{}",
        "\"use\"",
    ];
    for _ in 0..2_000 {
        let mut doc = String::from("{\"format\":1,\"registers\":[");
        for i in 0..rng.next() % 3 {
            if i > 0 {
                doc.push(',');
            }
            doc.push_str(&format!(
                "{{\"name\":\"{}\",\"kind\":\"{}\",\"initial\":{}}}",
                rng.pick(&names),
                rng.pick(&["int", "bits", "wat"]),
                rng.pick(&values),
            ));
        }
        doc.push_str("],\"sequences\":[");
        for i in 0..rng.next() % 3 {
            if i > 0 {
                doc.push(',');
            }
            doc.push_str(&format!("{{\"name\":\"{}\",\"steps\":[", rng.pick(&names)));
            for j in 0..rng.next() % 4 {
                if j > 0 {
                    doc.push(',');
                }
                doc.push_str(rng.pick(&[
                    "{\"call\":\"ping\"}",
                    "{\"wait_ms\":-5}",
                    "{\"wait_range\":[9,1]}",
                    "{\"emit\":\"use\",\"to\":\"global\"}",
                    "{\"reg\":\"stage\",\"add\":1}",
                    "{\"label\":\"x\"}",
                    "{\"branch_if\":{\"reg\":\"stage\",\"eq\":1},\"to\":\"x\"}",
                    "{\"halt\":true}",
                ]));
            }
            doc.push_str("]}");
        }
        doc.push_str("]}");
        let mut script = AuthoredScript::new();
        if script
            .add_companion(doc.as_bytes(), JsonLimits::DEFAULT)
            .is_ok()
        {
            for policy in [LoadPolicy::Strict, LoadPolicy::Lenient] {
                let _ = MapScripting::load(&registry, &script, policy, RuntimeLimits::DEFAULT);
            }
        }
    }
}

#[test]
fn hostile_lump_values_never_panic() {
    let registry = game_registry();
    let long = vec![b'a'; 1023];
    let values: Vec<&[u8]> = vec![
        b"\xff\xfe",
        &long,
        b"",
        b"{not json",
        b"gate",
        b"\x00hidden",
    ];
    for value in values {
        let pairs: Vec<(&[u8], &[u8])> = vec![
            (b"targetname", value),
            (b"target", value),
            (b"scriptname", value),
            (b"on_use", value),
            (b"classname", b"\xff"),
        ];
        match EntityBinding::from_pairs(ent(1), 1, 0, pairs) {
            Ok(binding) => {
                let mut script = AuthoredScript::new();
                script.bindings.push(binding);
                for policy in [LoadPolicy::Strict, LoadPolicy::Lenient] {
                    let _ = MapScripting::load(&registry, &script, policy, RuntimeLimits::DEFAULT);
                }
            }
            Err(diagnostic) => {
                assert_eq!(diagnostic.kind, map_scripting::DiagnosticKind::NotUtf8);
            }
        }
    }
}

#[test]
#[ignore = "fill 8b: seeded random emit graphs with zero waits: every emit returns with started <= max_dispatch_per_emit and steps <= max_steps_per_emit"]
fn hostile_graphs_stay_bounded() {}

#[test]
#[ignore = "fill 8b: times i32::MIN, i32::MAX, and due time overflow (time + wait past i32::MAX) never panic; overflow saturates the due time"]
fn extreme_times_never_panic() {}
