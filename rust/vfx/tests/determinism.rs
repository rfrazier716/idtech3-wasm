//! Determinism: the same inputs give the same scene calls and state.
//!
//! The crate has no clocks, randomness or statics; these cases pin it
//! by running each surface twice and comparing recorded output bit for
//! bit, plus a pinned FNV-1a digest of a fixed session's polygon
//! stream (counts fed as `u64`, shader as `i64`, floats by bits), so
//! the same stream can be rechecked under wasm.

mod common;

use common::{PlaneWorld, RecordingScene, SceneCall, lcg_f32};
use vfx::{
    Billboard, BounceParams, DepthOrder, EffectPool, FadeCurve, FragmentMotion, FragmentOutcome,
    MarkPoly, MarkPool, RibbonPoint, RibbonTrail, ScaleCurve, ShaderHandle, Trajectory,
    TrajectoryKind, Vec3, color_bytes, emit_billboard, fade_byte, step_fragment,
};

enum Effect {
    Puff {
        origin: Vec3,
        curve: FadeCurve,
        scale: ScaleCurve,
    },
    Gib {
        motion: FragmentMotion,
        drawn: Vec3,
        end_ms: i32,
    },
}

/// One seeded session: pool stepping with fragment bounces and
/// marks, depth-sorted billboards, a ribbon trail, mark submission.
fn run_session() -> RecordingScene {
    let mut state = 0x5e5510_u64;
    let mut pool: EffectPool<Effect> = EffectPool::with_capacity(128);
    let mut marks = MarkPool::with_capacity(64);
    let mut trail = RibbonTrail::with_capacity(32);
    let mut order = DepthOrder::with_capacity(128);
    let mut world = PlaneWorld::floor(0.0);
    let mut scene = RecordingScene::new();
    let view_axis: [Vec3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

    for i in 0..24 {
        let base = [
            lcg_f32(&mut state, -100.0, 100.0),
            lcg_f32(&mut state, -100.0, 100.0),
            lcg_f32(&mut state, 50.0, 150.0),
        ];
        let delta = [
            lcg_f32(&mut state, -150.0, 150.0),
            lcg_f32(&mut state, -150.0, 150.0),
            lcg_f32(&mut state, 0.0, 250.0),
        ];
        pool.spawn(Effect::Gib {
            motion: FragmentMotion {
                pos: Trajectory {
                    kind: TrajectoryKind::Gravity {
                        accel: [0.0, 0.0, -800.0],
                    },
                    time_ms: 0,
                    duration_ms: 0,
                    base,
                    delta,
                },
                bounce_factor: 0.45,
            },
            drawn: base,
            end_ms: 4000 + i * 100,
        });
    }

    for frame in 1..=240 {
        let now = frame * 16;
        if frame % 6 == 0 {
            let origin = [
                lcg_f32(&mut state, -80.0, 80.0),
                lcg_f32(&mut state, -80.0, 80.0),
                lcg_f32(&mut state, 10.0, 120.0),
            ];
            pool.spawn(Effect::Puff {
                origin,
                curve: FadeCurve::fade_in_then_out(now, 200, now + 1500),
                scale: ScaleCurve {
                    base: 8.0,
                    growth: 24.0,
                },
            });
            trail.push(
                now,
                RibbonPoint {
                    origin: [frame as f32 * 2.0, ((frame % 20) as f32 - 10.0) * 2.0, 60.0],
                    half_width: 3.0,
                    rgba: [255, 200, 100, 255],
                    u: frame as f32 / 256.0,
                },
            );
        }
        trail.expire(now, 800);

        // Step effects; gibs bounce and leave marks, puffs expire.
        let mut puff_origins: Vec<Vec3> = Vec::new();
        pool.step(|effect, _spawner| match effect {
            Effect::Puff { origin, curve, .. } => {
                if curve.expired(now) {
                    false
                } else {
                    puff_origins.push(*origin);
                    true
                }
            }
            Effect::Gib {
                motion,
                drawn,
                end_ms,
            } => {
                if now >= *end_ms {
                    return false;
                }
                match step_fragment(
                    motion,
                    *drawn,
                    now,
                    16,
                    &BounceParams::STOCK,
                    &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
                ) {
                    Ok(FragmentOutcome::Moved { origin }) => *drawn = origin,
                    Ok(FragmentOutcome::Bounced { trace, .. }) => {
                        let frame = vfx::ImpactFrame::new(
                            trace.end_pos,
                            trace.plane.normal,
                            (now % 360) as f32,
                            16.0,
                        );
                        if let Some(frame) = frame {
                            let corners = frame.corners();
                            let verts: Vec<_> = corners
                                .iter()
                                .map(|c| frame.vertex(*c, color_bytes([0.2, 0.2, 0.2, 1.0])))
                                .collect();
                            marks.add(MarkPoly::new(
                                ShaderHandle(11),
                                now,
                                3000,
                                1000,
                                true,
                                [0.2, 0.2, 0.2, 1.0],
                                &verts,
                            ));
                        }
                    }
                    Ok(FragmentOutcome::Resting) => {}
                    Err(()) => unreachable!(),
                }
                true
            }
        });

        // Puffs back to front.
        order.sort_back_to_front(
            puff_origins.iter().copied(),
            [-300.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
        );
        let puff_list: Vec<&Effect> = pool
            .iter()
            .filter(|e| matches!(e, Effect::Puff { .. }))
            .collect();
        for index in order.indices() {
            if let Effect::Puff {
                origin,
                curve,
                scale,
            } = puff_list[index]
            {
                let fade = curve.sample(now);
                let radius = scale.at(fade);
                emit_billboard(
                    &mut scene,
                    ShaderHandle(5),
                    &Billboard {
                        origin: *origin,
                        half_width: radius,
                        half_height: radius,
                        rotation_deg: (now % 180) as f32,
                        rgba: [255, 255, 255, fade_byte(fade, 0.8)],
                    },
                    &view_axis,
                );
            }
        }
        trail.emit(&mut scene, ShaderHandle(6), [-300.0, 0.0, 60.0]);
        marks.submit(now, &mut scene);
    }
    scene
}

fn digest(scene: &RecordingScene) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut feed = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    let polys = scene.polys();
    feed(&(polys.len() as u64).to_le_bytes());
    for (shader, verts) in &polys {
        feed(&(shader.0 as i64).to_le_bytes());
        feed(&(verts.len() as u64).to_le_bytes());
        for vert in verts {
            for lane in vert.xyz {
                feed(&lane.to_bits().to_le_bytes());
            }
            for lane in vert.st {
                feed(&lane.to_bits().to_le_bytes());
            }
            feed(&vert.modulate);
        }
    }
    hash
}

#[test]
fn same_frames_same_polys() {
    let first = run_session();
    let second = run_session();
    assert_eq!(first.calls.len(), second.calls.len());
    for (a, b) in first.calls.iter().zip(&second.calls) {
        match (a, b) {
            (
                SceneCall::Poly {
                    shader: sa,
                    verts: va,
                },
                SceneCall::Poly {
                    shader: sb,
                    verts: vb,
                },
            ) => {
                assert_eq!(sa, sb);
                assert!(common::same_bits(va, vb));
            }
            _ => panic!("only polys expected: {a:?} {b:?}"),
        }
    }
    assert!(!first.calls.is_empty());
    // Pinned digest of the fixed session's polygon stream.
    assert_eq!(digest(&first), DIGEST);
}

/// FNV-1a over the session polygon stream; see `digest`.
const DIGEST: u64 = 0x28af_4adc_bfaf_37f6;

#[test]
fn frame_rate_does_not_move_free_flight() {
    let make = || FragmentMotion {
        pos: Trajectory {
            kind: TrajectoryKind::Gravity {
                accel: [0.0, 0.0, -800.0],
            },
            time_ms: 0,
            duration_ms: 0,
            base: [0.0, 0.0, 500.0],
            delta: [40.0, 10.0, 100.0],
        },
        bounce_factor: 0.5,
    };
    let run = |frame_ms: i32| {
        let mut world = PlaneWorld::floor(-1000.0);
        let mut frag = make();
        let mut drawn = frag.pos.base;
        let mut origins = Vec::new();
        let mut now = 0;
        while now < 800 {
            now += frame_ms;
            let outcome = step_fragment(
                &mut frag,
                drawn,
                now,
                frame_ms,
                &BounceParams::STOCK,
                &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
            )
            .unwrap();
            match outcome {
                FragmentOutcome::Moved { origin } => {
                    drawn = origin;
                    origins.push((now, origin));
                }
                other => panic!("free flight expected, got {other:?}"),
            }
        }
        origins
    };
    let fine = run(8);
    let coarse = run(50);
    for (now, origin) in &coarse {
        // Shared times: 400 and 800 are multiples of both frames.
        if now % 8 == 0 {
            let fine_origin = fine.iter().find(|(t, _)| t == now).unwrap().1;
            assert_eq!(*origin, fine_origin, "at {now}");
        }
    }
}
