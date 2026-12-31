//! Determinism: fixed inputs give pinned bits.
//!
//! Each digest is FNV-1a 64 over the bits of a fixed input sweep. The
//! values were computed once, checked against the C oracles in the
//! other test files, and recorded here.

mod common;

use world_entities::{
    FieldValue, aim_at_apex, angles_stock, movedir_from_angles, mover_rider_delta,
    parse_entity_lump,
};

fn digest_field_and_parse() -> u64 {
    let mut hash = common::FNV_START;
    for s in [
        b"".as_slice(),
        b" 42",
        b"-13.75x",
        b".5 1 2",
        b"1,2,3",
        b"99999999999",
        b"0.1 0.2 0.3",
        b"-0",
        b"1e3",
        b"\x80\xff7.5",
    ] {
        let v = FieldValue(s);
        common::fnv(&mut hash, &v.i32_stock().to_le_bytes());
        common::fnv(&mut hash, &v.f32_stock().to_bits().to_le_bytes());
        for lane in v.vec3_stock() {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
        common::fnv(&mut hash, &v.spawnflags_stock().to_le_bytes());
        match v.f32_strict() {
            Ok(f) => common::fnv(&mut hash, &f.to_bits().to_le_bytes()),
            Err(e) => common::fnv(&mut hash, format!("{e:?}").as_bytes()),
        }
    }
    for item in parse_entity_lump(common::STOCK_LUMP) {
        let record = item.unwrap();
        common::fnv(&mut hash, &(record.index() as u64).to_le_bytes());
        common::fnv(&mut hash, &(record.byte_offset() as u64).to_le_bytes());
        for (key, value) in record.pairs() {
            common::fnv(&mut hash, key);
            common::fnv(&mut hash, value.as_bytes());
        }
        for lane in angles_stock(&record) {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
        for lane in movedir_from_angles(angles_stock(&record)) {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
    }
    hash
}

fn digest_rider_and_aim() -> u64 {
    let mut hash = common::FNV_START;
    let mut state = 0x5a11_u64;
    for _ in 0..2000 {
        let mut vec = |scale: f32| {
            [
                (common::lcg(&mut state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(&mut state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
                (common::lcg(&mut state) % 20001) as f32 / 100.0 * scale - 100.0 * scale,
            ]
        };
        let pivot = vec(4.0);
        let translation = vec(0.1);
        let amove = vec(0.9);
        let origin = vec(4.0);
        let delta = mover_rider_delta(pivot, translation, amove, origin);
        for lane in delta
            .rotation_offset
            .iter()
            .chain(delta.apply_sequential(origin).iter())
            .chain(delta.apply_combined(origin).iter())
        {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
        common::fnv(&mut hash, &delta.yaw_deg.to_bits().to_le_bytes());
        let apex = [
            origin[0] + translation[0] * 100.0,
            origin[1] + translation[1] * 100.0,
            origin[2] + 100.0 + amove[0].abs(),
        ];
        if let Ok(velocity) = aim_at_apex(origin, apex, 800.0) {
            for lane in velocity {
                common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
            }
        }
    }
    hash
}

#[test]
fn field_and_parse_digest_pinned() {
    assert_eq!(digest_field_and_parse(), 0x1126_b3b3_ed38_29ab);
    // Same input, same bits, run twice.
    assert_eq!(digest_field_and_parse(), digest_field_and_parse());
}

#[test]
fn rider_and_aim_digest_pinned() {
    assert_eq!(digest_rider_and_aim(), 0x9d53_4860_7735_f8e5);
    assert_eq!(digest_rider_and_aim(), digest_rider_and_aim());
}

#[test]
#[ignore = "fill 5b: 200 ticks of the common door/train/bobber/pendulum scene plus a fixed push sequence"]
fn mover_and_push_digest_pinned() {}

#[test]
#[ignore = "fill 5b: server mover updates, encoded as the test's own words and decoded, evaluate to the same bits on the client side at every tick"]
fn server_and_client_agree_on_mover_positions() {}
