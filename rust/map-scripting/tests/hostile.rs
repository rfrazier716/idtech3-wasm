//! Hostile input (both slices): every input is accepted without
//! panicking, and work stays bounded.

mod common;

use common::*;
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
fn hostile_graphs_stay_bounded() {
    use map_scripting::{AuthoredOp, AuthoredTarget, EventTarget, OnBusy};
    use std::borrow::Cow;
    let mut rng = Seeded(0x0bad_5eed);
    for _case in 0..200 {
        // Random zero-wait emit graph over 8 entities, each sequence
        // emitting to 0..3 random groups (cycles included).
        let mut sequences = Vec::new();
        let mut bindings = Vec::new();
        for i in 0..8 {
            let mut steps = vec![call("ping")];
            for _ in 0..rng.next() % 4 {
                let group: &'static str = ["g0", "g1", "g2", "g3"][(rng.next() % 4) as usize];
                steps.push(step(AuthoredOp::Emit {
                    to: AuthoredTarget::Group(Cow::Borrowed(group)),
                    event: Cow::Borrowed("use"),
                    pick_one: rng.next().is_multiple_of(2),
                }));
            }
            sequences.push(seq(
                Box::leak(format!("s{i}").into_boxed_str()),
                OnBusy::Parallel,
                steps,
            ));
            let group: &'static str = ["g0", "g1", "g2", "g3"][(rng.next() % 4) as usize];
            bindings.push(binding(
                i,
                &[group],
                None,
                &[(
                    "use",
                    Box::leak(format!("s{i}").into_boxed_str()) as &'static str,
                )],
            ));
        }
        let limits = RuntimeLimits {
            max_dispatch_per_emit: 64,
            max_steps_per_emit: 256,
            ..RuntimeLimits::DEFAULT
        };
        let (mut registry, mut scripting) = load_custom_limits(sequences, bindings, limits, vec![]);
        let mut game = FakeGame::default();
        let mut draw = StockRand { seed: 7 };
        for entity in 0..8 {
            let report = emit(
                &mut scripting,
                &mut registry,
                &mut game,
                EventTarget::Entity(ent(entity)),
                "use",
                None,
                0,
                &mut draw,
            );
            assert!(report.started <= 64, "{report:?}");
            assert!(report.steps <= 256, "{report:?}");
        }
        for t in (50..2000).step_by(50) {
            let report = scripting.tick(&mut registry, &mut game, t, &mut draw);
            assert!(report.steps <= RuntimeLimits::DEFAULT.max_steps_per_tick);
        }
    }
}

#[test]
fn extreme_times_never_panic() {
    use map_scripting::{AuthoredOp, EventTarget, OnBusy};
    let (mut registry, mut scripting) = load_custom(
        vec![
            seq(
                "waiter",
                OnBusy::Parallel,
                vec![wait_ms(i32::MAX), call("ping")],
            ),
            seq(
                "stock",
                OnBusy::Parallel,
                vec![
                    step(AuthoredOp::WaitStock {
                        wait_s: 1e30,
                        random_s: -1e30,
                    }),
                    call("ping"),
                ],
            ),
        ],
        vec![binding(
            1,
            &[],
            None,
            &[("use", "waiter"), ("trigger", "stock")],
        )],
    );
    let mut game = FakeGame::default();
    let mut rng = StockRand { seed: 1 };
    for t in [i32::MIN, -1, 0, i32::MAX - 10, i32::MAX] {
        emit(
            &mut scripting,
            &mut registry,
            &mut game,
            EventTarget::Entity(ent(1)),
            "use",
            None,
            t,
            &mut rng,
        );
        emit(
            &mut scripting,
            &mut registry,
            &mut game,
            EventTarget::Entity(ent(1)),
            "trigger",
            None,
            t,
            &mut rng,
        );
        scripting.tick(&mut registry, &mut game, t, &mut rng);
    }
    // Due times saturate at i32::MAX, so a tick there fires them.
    scripting.tick(&mut registry, &mut game, i32::MAX, &mut rng);
    assert!(!game.calls.is_empty());
    scripting.reset(i32::MIN);
    scripting.tick(&mut registry, &mut game, i32::MIN, &mut rng);
}
