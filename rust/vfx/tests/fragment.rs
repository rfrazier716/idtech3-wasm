//! Fragment motion and bounce.
//!
//! Oracle: `OracleFragment` transcribes `CG_AddFragment` and
//! `CG_ReflectVelocity` (`engine/code/cgame/cg_localents.c`) with
//! `BG_EvaluateTrajectory`/`BG_EvaluateTrajectoryDelta` for
//! `TR_GRAVITY` (`engine/code/game/bg_misc.c`, gravity 800), in f32,
//! over the same `PlaneWorld` trace, minus the game-policy arms
//! (blood trail, marks, sounds, nodrop, sink, tumble). It tracks the
//! stock `le->pos` and `refEntity.origin` after each frame.
//!
//! Note: the sync crate's gravity position associates
//! `(0.5 * t * t) * accel` where BG associates
//! `0.5 * DEFAULT_GRAVITY * t * t`; those round a few ulp apart and
//! the difference amplifies through bounce fractions. Trajectory
//! evaluation is the sync crate's contract (reviewed there), so the
//! oracle evaluates position the sync way and transcribes BG
//! velocity (bit-identical either way), reflect and stop exactly.

mod common;

use common::{PlaneWorld, lcg_f32};
use contracts::{HitEntity, Plane};
use vfx::{
    BounceParams, FragmentMotion, FragmentOutcome, TraceResult, Trajectory, TrajectoryKind, Vec3,
    reflect_velocity, step_fragment,
};

const GRAVITY: f32 = 800.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum OracleKind {
    Gravity,
    Stationary,
}

/// Stock localEntity fragment state: pos trajectory + drawn origin.
struct OracleFragment {
    kind: OracleKind,
    time: i32,
    base: Vec3,
    delta: Vec3,
    bounce_factor: f32,
    drawn: Vec3,
}

impl OracleFragment {
    fn evaluate(&self, at: i32) -> Vec3 {
        match self.kind {
            OracleKind::Stationary => self.base,
            OracleKind::Gravity => {
                // Sync Trajectory::position_at for Gravity, accel
                // [0, 0, -800]: ma(ma(base, t, delta), 0.5*t*t, accel).
                let dt = (at - self.time) as f32 * 0.001;
                let accel = [0.0, 0.0, -GRAVITY];
                let mut result = [
                    self.base[0] + dt * self.delta[0],
                    self.base[1] + dt * self.delta[1],
                    self.base[2] + dt * self.delta[2],
                ];
                for i in 0..3 {
                    result[i] += 0.5 * dt * dt * accel[i];
                }
                result
            }
        }
    }

    fn evaluate_delta(&self, at: i32) -> Vec3 {
        match self.kind {
            OracleKind::Stationary => [0.0; 3],
            OracleKind::Gravity => {
                let dt = (at - self.time) as f32 * 0.001;
                let mut result = self.delta;
                result[2] -= GRAVITY * dt;
                result
            }
        }
    }

    /// CG_AddFragment + CG_ReflectVelocity, policy arms removed.
    /// Answers (bounced, stopped).
    fn step(&mut self, world: &mut PlaneWorld, now: i32, frame: i32) -> (bool, bool) {
        if self.kind == OracleKind::Stationary {
            return (false, true);
        }
        let new_origin = self.evaluate(now);
        let trace = world.trace(self.drawn, new_origin);
        if trace.fraction == 1.0 {
            self.drawn = new_origin;
            return (false, false);
        }
        // CG_ReflectVelocity.
        let hit_time = (now - frame) as f32 + frame as f32 * trace.fraction;
        let velocity = self.evaluate_delta(hit_time as i32);
        let dot = velocity[0] * trace.plane.normal[0]
            + velocity[1] * trace.plane.normal[1]
            + velocity[2] * trace.plane.normal[2];
        for i in 0..3 {
            self.delta[i] = velocity[i] + -2.0 * dot * trace.plane.normal[i];
        }
        for i in 0..3 {
            self.delta[i] *= self.bounce_factor;
        }
        self.base = trace.end_pos;
        self.time = now;
        let mut stopped = false;
        if trace.all_solid
            || (trace.plane.normal[2] > 0.0
                && (self.delta[2] < 40.0 || self.delta[2] < -(frame as f32) * self.delta[2]))
        {
            self.kind = OracleKind::Stationary;
            stopped = true;
        }
        (true, stopped)
    }
}

fn gravity_motion(base: Vec3, delta: Vec3, time: i32, bounce: f32) -> FragmentMotion {
    FragmentMotion {
        pos: Trajectory {
            kind: TrajectoryKind::Gravity {
                accel: [0.0, 0.0, -GRAVITY],
            },
            time_ms: time,
            duration_ms: 0,
            base,
            delta,
        },
        bounce_factor: bounce,
    }
}

fn bits_close(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits()
}

#[test]
fn free_flight_follows_the_trajectory() {
    let mut world = PlaneWorld::floor(-1000.0);
    let mut frag = gravity_motion([0.0, 0.0, 100.0], [50.0, 20.0, 200.0], 0, 0.5);
    let mut drawn = frag.pos.base;
    for frame in 1..=50 {
        let now = frame * 16;
        let outcome = step_fragment(
            &mut frag,
            drawn,
            now,
            16,
            &BounceParams::STOCK,
            &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
        )
        .unwrap();
        match outcome {
            FragmentOutcome::Moved { origin } => {
                assert_eq!(origin, frag.pos.position_at(now));
                drawn = origin;
            }
            other => panic!("expected free flight, got {other:?}"),
        }
    }
}

#[test]
fn seeded_drops_match_stock_frame_by_frame() {
    let mut state = 0xd2095_u64;
    for case in 0..60 {
        let frame_ms = [8, 16, 33, 50][case % 4];
        // Floor plus a tilted plane.
        let mut world = PlaneWorld::floor(0.0);
        world.planes.push(Plane {
            normal: [0.6, 0.0, 0.8],
            dist: 60.0,
            kind: 3,
            signbits: 0,
        });
        let mut oracle_world = world.clone();
        let base = [
            lcg_f32(&mut state, -50.0, 50.0),
            lcg_f32(&mut state, -50.0, 50.0),
            lcg_f32(&mut state, 50.0, 200.0),
        ];
        let delta = [
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -50.0, 300.0),
        ];
        let bounce = lcg_f32(&mut state, 0.2, 0.9);
        let mut frag = gravity_motion(base, delta, 0, bounce);
        let mut oracle = OracleFragment {
            kind: OracleKind::Gravity,
            time: 0,
            base,
            delta,
            bounce_factor: bounce,
            drawn: base,
        };
        let mut drawn = base;
        for frame in 1..=200 {
            let now = frame * frame_ms;
            let outcome = step_fragment(
                &mut frag,
                drawn,
                now,
                frame_ms,
                &BounceParams::STOCK,
                &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
            )
            .unwrap();
            let (bounced, stopped) = oracle.step(&mut oracle_world, now, frame_ms);
            match outcome {
                FragmentOutcome::Moved { origin } => {
                    assert!(!bounced, "case {case} frame {frame}");
                    drawn = origin;
                }
                FragmentOutcome::Bounced { stopped: s, .. } => {
                    assert!(bounced, "case {case} frame {frame}");
                    assert_eq!(s, stopped, "case {case} frame {frame}");
                }
                FragmentOutcome::Resting => {
                    assert_eq!(oracle.kind, OracleKind::Stationary);
                }
            }
            // Trajectory state matches the oracle; drawn origin too
            // (gravity axis within the association bit, module docs).
            assert_eq!(frag.pos.time_ms, oracle.time, "case {case} frame {frame}");
            for i in 0..3 {
                assert!(
                    bits_close(frag.pos.base[i], oracle.base[i]),
                    "case {case} frame {frame} base[{i}] {} vs {}",
                    frag.pos.base[i],
                    oracle.base[i]
                );
                assert_eq!(
                    frag.pos.delta[i].to_bits(),
                    oracle.delta[i].to_bits(),
                    "case {case} frame {frame} delta[{i}]"
                );
                assert!(
                    bits_close(drawn[i], oracle.drawn[i]),
                    "case {case} frame {frame} drawn[{i}] {} vs {}",
                    drawn[i],
                    oracle.drawn[i]
                );
            }
            assert_eq!(frag.resting(), oracle.kind == OracleKind::Stationary);
        }
    }
}

#[test]
fn hit_time_truncates_like_stock() {
    // Large server time past 2^24 ms: the f32 hit time loses the
    // fraction's low bits exactly as stock's does.
    let start = 20_000_000i32;
    let mut world = PlaneWorld::floor(0.0);
    let mut frag = gravity_motion([0.0, 0.0, 10.0], [0.0, 0.0, -500.0], start, 0.5);
    let drawn = frag.pos.base;
    let now = start + 50;
    let outcome = step_fragment(
        &mut frag,
        drawn,
        now,
        50,
        &BounceParams::STOCK,
        &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
    )
    .unwrap();
    let trace = match outcome {
        FragmentOutcome::Bounced { trace, .. } => trace,
        other => panic!("expected bounce, got {other:?}"),
    };
    // Oracle: hitTime = cg.time - cg.frametime + cg.frametime *
    // fraction, truncated to int; velocity there; reflect; scale.
    let hit_time = ((now - 50) as f32 + 50.0f32 * trace.fraction) as i32;
    let dt = (hit_time - start) as f32 * 0.001;
    let vz = -500.0f32 - GRAVITY * dt;
    let want_vz = -vz * 0.5;
    assert_eq!(frag.pos.delta[2].to_bits(), want_vz.to_bits());
    assert_eq!(frag.pos.base, trace.end_pos);
    assert_eq!(frag.pos.time_ms, now);
}

#[test]
fn reflect_velocity_matches_stock() {
    let mut state = 0x9e71ec7_u64;
    for _ in 0..20_000 {
        let v = [
            lcg_f32(&mut state, -500.0, 500.0),
            lcg_f32(&mut state, -500.0, 500.0),
            lcg_f32(&mut state, -500.0, 500.0),
        ];
        let n_raw = [
            lcg_f32(&mut state, -1.0, 1.0),
            lcg_f32(&mut state, -1.0, 1.0),
            lcg_f32(&mut state, -1.0, 1.0),
        ];
        let len = (n_raw[0].powi(2) + n_raw[1].powi(2) + n_raw[2].powi(2)).sqrt();
        if len == 0.0 {
            continue;
        }
        let n = [n_raw[0] / len, n_raw[1] / len, n_raw[2] / len];
        let bounce = lcg_f32(&mut state, 0.0, 1.0);
        // Oracle: VectorMA(v, -2*dot, n) then VectorScale.
        let dot = v[0] * n[0] + v[1] * n[1] + v[2] * n[2];
        let mut want = [
            v[0] + -2.0 * dot * n[0],
            v[1] + -2.0 * dot * n[1],
            v[2] + -2.0 * dot * n[2],
        ];
        for lane in &mut want {
            *lane *= bounce;
        }
        let got = reflect_velocity(v, n, bounce);
        for i in 0..3 {
            assert_eq!(got[i].to_bits(), want[i].to_bits());
        }
    }
}

/// One bounce against a synthetic trace answer.
fn bounce_with(trace: TraceResult, velocity: Vec3, frame_ms: i32) -> (FragmentMotion, bool) {
    bounce_with_params(trace, velocity, frame_ms, &BounceParams::STOCK)
}

fn bounce_with_params(
    trace: TraceResult,
    velocity: Vec3,
    frame_ms: i32,
    params: &BounceParams,
) -> (FragmentMotion, bool) {
    let mut frag = FragmentMotion {
        pos: Trajectory {
            kind: TrajectoryKind::Linear,
            time_ms: 0,
            duration_ms: 0,
            base: [0.0, 0.0, 10.0],
            delta: velocity,
        },
        bounce_factor: 1.0,
    };
    let outcome = step_fragment(
        &mut frag,
        [0.0, 0.0, 10.0],
        frame_ms,
        frame_ms,
        params,
        &mut |_, _| Ok::<_, ()>(trace),
    )
    .unwrap();
    match outcome {
        FragmentOutcome::Bounced { stopped, .. } => (frag, stopped),
        other => panic!("expected bounce, got {other:?}"),
    }
}

fn hit(normal: Vec3, all_solid: bool) -> TraceResult {
    TraceResult {
        all_solid,
        start_solid: all_solid,
        fraction: 0.5,
        end_pos: [0.0, 0.0, 5.0],
        plane: Plane {
            normal,
            dist: 5.0,
            kind: 3,
            signbits: 0,
        },
        surface_flags: 0,
        contents: 1,
        entity: HitEntity::World,
    }
}

#[test]
fn stop_rule_matches_stock() {
    // all_solid stops whatever the plane.
    let (_, stopped) = bounce_with(hit([0.0, 0.0, -1.0], true), [0.0, 0.0, -500.0], 16);
    assert!(stopped);
    // Up-facing, slow upward rebound: vz = 30 < 40 stops.
    let (_, stopped) = bounce_with(hit([0.0, 0.0, 1.0], false), [0.0, 0.0, -30.0], 16);
    assert!(stopped);
    // Up-facing, fast rebound continues.
    let (_, stopped) = bounce_with(hit([0.0, 0.0, 1.0], false), [0.0, 0.0, -300.0], 16);
    assert!(!stopped);
    // Still moving down after reflection (vz = -10) stops, but at
    // stock settings the first arm (vz < 40) already decides it:
    // the -frametime * vz arm can never be the sole cause with a
    // rest speed of 40 and a non-negative frame length, since
    // vz >= 40 makes -frame * vz <= 0 <= vz. It is unreachable in
    // stock play and only bites through the crate's parameters.
    let (_, stopped) = bounce_with(hit([0.0, 0.0, 1.0], false), [0.0, 0.0, 10.0], 16);
    assert!(stopped);
    // Isolate the second arm with a negative rest speed: reflected
    // vz = -10 is not under -50, so the first arm does not stop,
    // but -10 < -16 * -10 stops through the second arm alone.
    // Removing that arm from the stop rule fails this case.
    let negative_rest = BounceParams {
        up: [0.0, 0.0, 1.0],
        rest_speed: -50.0,
    };
    let (_, stopped) = bounce_with_params(
        hit([0.0, 0.0, 1.0], false),
        [0.0, 0.0, 10.0],
        16,
        &negative_rest,
    );
    assert!(stopped);
    // Same speeds with a negative frame length: -10 < -(-16) * -10
    // is -10 < -160, false, and the first arm still does not stop,
    // so the fragment continues. This pins the arm's sign.
    let (_, stopped) = bounce_with_params(
        hit([0.0, 0.0, 1.0], false),
        [0.0, 0.0, 10.0],
        -16,
        &negative_rest,
    );
    assert!(!stopped);
    // Down-facing (ceiling) and wall planes never stop by speed.
    let (_, stopped) = bounce_with(hit([0.0, 0.0, -1.0], false), [0.0, 0.0, 30.0], 16);
    assert!(!stopped);
    let (_, stopped) = bounce_with(hit([1.0, 0.0, 0.0], false), [-30.0, 0.0, 0.0], 16);
    assert!(!stopped);
}

#[test]
fn bounce_keeps_drawn_origin() {
    let mut world = PlaneWorld::floor(0.0);
    let mut frag = gravity_motion([0.0, 0.0, 30.0], [0.0, 0.0, 0.0], 0, 0.3);
    let mut drawn = frag.pos.base;
    let mut bounced_at = None;
    for frame in 1..=100 {
        let now = frame * 16;
        let before = drawn;
        let outcome = step_fragment(
            &mut frag,
            drawn,
            now,
            16,
            &BounceParams::STOCK,
            &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
        )
        .unwrap();
        match outcome {
            FragmentOutcome::Moved { origin } => drawn = origin,
            FragmentOutcome::Bounced { .. } => {
                // Drawn origin does not move on the bounce frame.
                assert_eq!(drawn, before);
                assert!(drawn[2] > 0.0, "rests above the surface");
                bounced_at = Some(now);
                break;
            }
            FragmentOutcome::Resting => panic!("resting before any bounce"),
        }
    }
    assert!(bounced_at.is_some());
}

#[test]
fn trajectory_restarts_at_hit_point() {
    let trace = hit([0.0, 0.0, 1.0], false);
    let (frag, stopped) = bounce_with(trace, [10.0, 20.0, -300.0], 16);
    assert!(!stopped);
    assert_eq!(frag.pos.base, trace.end_pos);
    assert_eq!(frag.pos.time_ms, 16);
    assert_eq!(frag.pos.kind, TrajectoryKind::Linear);
    assert_eq!(frag.pos.delta, [10.0, 20.0, 300.0]);
    let (frag, stopped) = bounce_with(trace, [10.0, 20.0, -30.0], 16);
    assert!(stopped);
    assert_eq!(frag.pos.kind, TrajectoryKind::Stationary);
    assert!(frag.resting());
}

#[test]
fn resting_makes_no_trace() {
    let mut frag = FragmentMotion {
        pos: Trajectory::stationary([1.0, 2.0, 3.0]),
        bounce_factor: 0.5,
    };
    assert!(frag.resting());
    let mut calls = 0;
    let outcome = step_fragment(
        &mut frag,
        [1.0, 2.0, 3.0],
        1000,
        16,
        &BounceParams::STOCK,
        &mut |s, e| {
            calls += 1;
            Ok::<_, ()>(TraceResult {
                all_solid: false,
                start_solid: false,
                fraction: 1.0,
                end_pos: e,
                plane: Plane::default(),
                surface_flags: 0,
                contents: 0,
                entity: HitEntity::None,
            })
            .map(|mut t| {
                t.end_pos = s;
                t
            })
        },
    )
    .unwrap();
    assert_eq!(outcome, FragmentOutcome::Resting);
    assert_eq!(calls, 0);
}

#[test]
fn custom_up_and_rest_speed() {
    // Ceiling world: up is -z, rest speed 100.
    let params = BounceParams {
        up: [0.0, 0.0, -1.0],
        rest_speed: 100.0,
    };
    let mut frag = FragmentMotion {
        pos: Trajectory {
            kind: TrajectoryKind::Linear,
            time_ms: 0,
            duration_ms: 0,
            base: [0.0; 3],
            delta: [0.0, 0.0, 80.0],
        },
        bounce_factor: 1.0,
    };
    // Hits a ceiling (normal -z, facing "up" in this world) and
    // rebounds at 80 < 100 along -z: stops.
    let outcome = step_fragment(&mut frag, [0.0; 3], 16, 16, &params, &mut |_, _| {
        Ok::<_, ()>(hit([0.0, 0.0, -1.0], false))
    })
    .unwrap();
    assert!(matches!(
        outcome,
        FragmentOutcome::Bounced { stopped: true, .. }
    ));
    // The same hit under STOCK params does not stop (ceiling).
    let (_, stopped) = bounce_with(hit([0.0, 0.0, -1.0], false), [0.0, 0.0, 80.0], 16);
    assert!(!stopped);
}

#[test]
fn trace_error_leaves_fragment_unchanged() {
    let mut frag = gravity_motion([0.0, 0.0, 100.0], [10.0, 0.0, 0.0], 0, 0.5);
    let before = frag;
    let drawn = frag.pos.base;
    let result = step_fragment(
        &mut frag,
        drawn,
        16,
        16,
        &BounceParams::STOCK,
        &mut |_, _| Err::<TraceResult, _>("fault"),
    );
    assert_eq!(result, Err("fault"));
    assert_eq!(frag, before);
}

#[test]
fn bounced_hands_back_the_whole_trace() {
    let mut trace = hit([0.0, 0.0, 1.0], false);
    trace.surface_flags = 0x4000;
    trace.contents = 0x2000;
    trace.entity = HitEntity::Entity(42);
    let mut frag = gravity_motion([0.0, 0.0, 10.0], [0.0, 0.0, -100.0], 0, 0.5);
    let drawn = frag.pos.base;
    let outcome = step_fragment(
        &mut frag,
        drawn,
        16,
        16,
        &BounceParams::STOCK,
        &mut |_, _| Ok::<_, ()>(trace),
    )
    .unwrap();
    match outcome {
        FragmentOutcome::Bounced { trace: got, .. } => assert_eq!(got, trace),
        other => panic!("expected bounce, got {other:?}"),
    }
}
