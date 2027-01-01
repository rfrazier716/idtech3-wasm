//! Determinism: fixed inputs give pinned bits.
//!
//! Each digest is FNV-1a 64 over the bits of a fixed input sweep. The
//! values were computed once, checked against the C oracles in the
//! other test files, and recorded here.

mod common;

use common::{BoxEnt, BoxWorld};
use contracts::EntityNum;
use world_entities::{
    Activation, BinaryMover, Bobber, FieldValue, MoverChannel, MoverDelta, Pendulum, PushScratch,
    TrainLeg, TrainMover, Trajectory, TrajectoryKind, aim_at_apex, angles_stock,
    movedir_from_angles, mover_rider_delta, parse_entity_lump, try_push_mover_team,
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

fn kind_code(kind: TrajectoryKind) -> u64 {
    match kind {
        TrajectoryKind::Stationary => 0,
        TrajectoryKind::Interpolate => 1,
        TrajectoryKind::Linear => 2,
        TrajectoryKind::LinearStop => 3,
        TrajectoryKind::Sine => 4,
        TrajectoryKind::Gravity { .. } => 5,
        TrajectoryKind::NonlinearStop => 6,
    }
}

fn hash_trajectory(hash: &mut u64, traj: &Trajectory) {
    common::fnv(hash, &kind_code(traj.kind).to_le_bytes());
    common::fnv(hash, &traj.time_ms.to_le_bytes());
    common::fnv(hash, &traj.duration_ms.to_le_bytes());
    for lane in traj.base.iter().chain(traj.delta.iter()) {
        common::fnv(hash, &lane.to_bits().to_le_bytes());
    }
}

/// 200 ticks of the door/train/bobber/pendulum scene plus a fixed
/// push sequence (a rider on the plat, a box in the door's path).
/// Returns the digest and every trajectory update the server issued,
/// with the tick it was issued at.
fn scene() -> (u64, Vec<(i32, Trajectory)>) {
    let mut hash = common::FNV_START;
    let mut updates = Vec::new();
    let mut world = BoxWorld::new(16);
    let door_ent = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 32.0], [-32.0, -8.0, -32.0], [32.0, 8.0, 32.0]),
    );
    let plat = world.add(
        2,
        BoxEnt::new([256.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let train_ent = world.add(3, BoxEnt::new([256.0, 0.0, 64.0], [-32.0; 3], [32.0; 3]));
    let mut rider = BoxEnt::new([256.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]);
    rider.pushable = true;
    rider.ground = Some(plat);
    let rider = world.add(4, rider);
    let mut bx = BoxEnt::new([0.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]);
    bx.pushable = true;
    let bx = world.add(5, bx);
    let mut scratch = PushScratch::new();
    let mut replicated = [Trajectory::stationary([0.0; 3]); 16];

    let mut door = BinaryMover::new(
        MoverChannel::Origin,
        [0.0, 0.0, 32.0],
        [0.0, 56.0, 32.0],
        200.0,
        2000,
    );
    let mut plat_mover = BinaryMover::new(
        MoverChannel::Origin,
        [256.0, 0.0, 0.0],
        [256.0, 0.0, 128.0],
        150.0,
        1000,
    );
    let corners = [
        TrainLeg {
            from: [256.0, 0.0, 64.0],
            to: [512.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 0,
        },
        TrainLeg {
            from: [512.0, 0.0, 64.0],
            to: [512.0, 256.0, 64.0],
            speed: 240.0,
            wait_ms: 0,
        },
        TrainLeg {
            from: [512.0, 256.0, 64.0],
            to: [256.0, 0.0, 64.0],
            speed: 0.0,
            wait_ms: 1500,
        },
    ];
    let mut train = TrainMover::new(corners[0].from, 120.0);
    let mut leg = 0usize;
    let bobber = Bobber {
        origin: [0.0; 3],
        axis: 0,
        height: 24.0,
        period_s: 3.0,
        phase: 0.25,
    };
    let pendulum = Pendulum {
        base_angles: [0.0; 3],
        swing_deg: 40.0,
        phase: 0.0,
        period_ms: Pendulum::period_ms(-64.0, 800.0),
    };
    updates.push((0, bobber.update().trajectory));
    updates.push((0, pendulum.update().trajectory));

    let apply = |replicated: &mut [Trajectory; 16],
                 updates: &mut Vec<(i32, Trajectory)>,
                 num: EntityNum,
                 now: i32,
                 update: world_entities::MoverUpdate| {
        replicated[num.index()] = update.trajectory;
        updates.push((now, update.trajectory));
    };

    for tick in 0..200i32 {
        let now = tick * 50;
        common::fnv(&mut hash, &(tick as u64).to_le_bytes());
        if tick == 0 {
            let (update, _) = train.start_leg(corners[leg], now);
            apply(&mut replicated, &mut updates, train_ent, now, update);
        }
        if tick == 5
            && let Activation::Move { update, .. } = door.activate(now)
        {
            apply(&mut replicated, &mut updates, door_ent, now, update);
        }
        if tick == 20
            && let Activation::Move { update, .. } = plat_mover.activate(now)
        {
            apply(&mut replicated, &mut updates, plat, now, update);
        }
        for (num, mover) in [(door_ent, &mut door), (plat, &mut plat_mover)] {
            let ent = *world.ent(num);
            let part = MoverDelta::from_trajectories(
                num,
                &replicated[num.index()],
                &Trajectory::stationary([0.0; 3]),
                now,
                ent.origin,
                ent.angles,
                (ent.mins, ent.maxs),
                (ent.absmin(), ent.absmax()),
            );
            let result = try_push_mover_team(&[part], &mut world, &mut scratch);
            common::fnv(&mut hash, &(result.is_ok() as u64).to_le_bytes());
            let step = mover.step(now, result.is_ok());
            common::fnv(
                &mut hash,
                &(match step.arrival {
                    None => 0u64,
                    Some(world_entities::Arrival::Pos1) => 1,
                    Some(world_entities::Arrival::Pos2) => 2,
                    Some(world_entities::Arrival::LegEnd) => 3,
                })
                .to_le_bytes(),
            );
            if let Some(update) = step.update {
                apply(&mut replicated, &mut updates, num, now, update);
            }
        }
        // Train team.
        let ent = *world.ent(train_ent);
        let part = MoverDelta::from_trajectories(
            train_ent,
            &replicated[train_ent.index()],
            &Trajectory::stationary([0.0; 3]),
            now,
            ent.origin,
            ent.angles,
            (ent.mins, ent.maxs),
            (ent.absmin(), ent.absmax()),
        );
        let result = try_push_mover_team(&[part], &mut world, &mut scratch);
        common::fnv(&mut hash, &(result.is_ok() as u64).to_le_bytes());
        let step = train.step(now, result.is_ok());
        if let Some(update) = step.update {
            apply(&mut replicated, &mut updates, train_ent, now, update);
        }
        if step.arrival == Some(world_entities::Arrival::LegEnd) {
            common::fnv(&mut hash, &3u64.to_le_bytes());
            leg = (leg + 1) % corners.len();
            let (update, _) = train.start_leg(corners[leg], now);
            apply(&mut replicated, &mut updates, train_ent, now, update);
        }
        for num in [door_ent, plat, train_ent, rider, bx] {
            for lane in world.ent(num).origin {
                common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
            }
            hash_trajectory(&mut hash, &replicated[num.index()]);
        }
        for lane in bobber.update().trajectory.position_at(now) {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
        for lane in pendulum.update().trajectory.position_at(now) {
            common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
        }
    }
    common::fnv(&mut hash, &(updates.len() as u64).to_le_bytes());
    (hash, updates)
}

#[test]
fn mover_and_push_digest_pinned() {
    let (digest, _) = scene();
    assert_eq!(digest, 0x308c_7b12_d9b7_bfa5);
    assert_eq!(scene().0, digest);
}

/// The test's own wire words for a trajectory: kind, time, duration,
/// base and delta bits.
fn encode(traj: &Trajectory) -> [u32; 9] {
    [
        kind_code(traj.kind) as u32,
        traj.time_ms as u32,
        traj.duration_ms as u32,
        traj.base[0].to_bits(),
        traj.base[1].to_bits(),
        traj.base[2].to_bits(),
        traj.delta[0].to_bits(),
        traj.delta[1].to_bits(),
        traj.delta[2].to_bits(),
    ]
}

fn decode(words: [u32; 9]) -> Trajectory {
    Trajectory {
        kind: match words[0] {
            0 => TrajectoryKind::Stationary,
            1 => TrajectoryKind::Interpolate,
            2 => TrajectoryKind::Linear,
            3 => TrajectoryKind::LinearStop,
            4 => TrajectoryKind::Sine,
            6 => TrajectoryKind::NonlinearStop,
            other => panic!("kind word {other}"),
        },
        time_ms: words[1] as i32,
        duration_ms: words[2] as i32,
        base: [
            f32::from_bits(words[3]),
            f32::from_bits(words[4]),
            f32::from_bits(words[5]),
        ],
        delta: [
            f32::from_bits(words[6]),
            f32::from_bits(words[7]),
            f32::from_bits(words[8]),
        ],
    }
}

#[test]
fn server_and_client_agree_on_mover_positions() {
    let (_, updates) = scene();
    assert!(updates.len() > 10);
    for (issued_at, traj) in &updates {
        let decoded = decode(encode(traj));
        assert_eq!(&decoded, traj);
        for at in [
            *issued_at,
            issued_at + 50,
            issued_at + 1000,
            issued_at + 60000,
        ] {
            let server = traj.position_at(at);
            let client = decoded.position_at(at);
            for lane in 0..3 {
                assert_eq!(server[lane].to_bits(), client[lane].to_bits());
            }
        }
    }
}
