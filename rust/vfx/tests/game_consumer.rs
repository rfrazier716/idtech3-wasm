//! Plays the game consumer end to end.
//!
//! A test game owns, in its session state, an `EffectPool<Effect>`
//! (its own enum: smoke puff, gib fragment, rocket trail, rail
//! ribbon), a `MarkPool`, a `DepthOrder` and a seeded LCG of its
//! own, all sized at `session_begin` and dropped at `session_end`.
//! Its `session_frame(now_ms, frame_ms)` steps the pool, samples
//! `FadeCurve`s, steps fragments over a `PlaneWorld` trace closure,
//! leaves a mark through `ImpactFrame` on a bounce (clipping is the
//! test's own square-on-floor clip, standing in for the engine's
//! `mark_fragments`), spawns puffs from a trail effect, emits
//! billboards and ribbons back to front, and submits marks into a
//! `RecordingScene`. Sounds and policy are the game's; the crate
//! makes none.

mod common;

use common::{PlaneWorld, RecordingScene, SceneCall, lcg, lcg_f32};
use vfx::{
    Billboard, BounceParams, DepthOrder, EffectPool, FadeCurve, FragmentMotion, FragmentOutcome,
    ImpactFrame, MarkPoly, MarkPool, RibbonPoint, RibbonTrail, ScaleCurve, ShaderHandle,
    Trajectory, TrajectoryKind, Vec3, color_bytes, emit_billboard, fade_byte, step_fragment,
};

enum Effect {
    Puff {
        origin: Vec3,
        curve: FadeCurve,
        drawn_alpha: u8,
    },
    Gib {
        motion: FragmentMotion,
        drawn: Vec3,
        end_ms: i32,
    },
    Rocket {
        origin: Vec3,
        velocity: Vec3,
        end_ms: i32,
    },
    Rail {
        trail: RibbonTrail,
        end_ms: i32,
    },
}

struct Game {
    pool: EffectPool<Effect>,
    marks: MarkPool,
    order: DepthOrder,
    world: PlaneWorld,
    scene: RecordingScene,
    rng: u64,
    marks_left: usize,
    puffs_drawn: usize,
}

impl Game {
    fn session_begin(capacity: usize) -> Self {
        Self {
            pool: EffectPool::with_capacity(capacity),
            marks: MarkPool::with_capacity(128),
            order: DepthOrder::with_capacity(capacity),
            world: PlaneWorld::floor(0.0),
            scene: RecordingScene::new(),
            rng: 0x6a9e,
            marks_left: 0,
            puffs_drawn: 0,
        }
    }

    fn session_end(&mut self) {
        self.pool.clear();
        self.marks.clear();
    }

    fn spawn_gib(&mut self, now: i32) {
        let base = [
            lcg_f32(&mut self.rng, -50.0, 50.0),
            lcg_f32(&mut self.rng, -50.0, 50.0),
            lcg_f32(&mut self.rng, 60.0, 140.0),
        ];
        let delta = [
            lcg_f32(&mut self.rng, -180.0, 180.0),
            lcg_f32(&mut self.rng, -180.0, 180.0),
            lcg_f32(&mut self.rng, 0.0, 220.0),
        ];
        self.pool.spawn(Effect::Gib {
            motion: FragmentMotion {
                pos: Trajectory {
                    kind: TrajectoryKind::Gravity {
                        accel: [0.0, 0.0, -800.0],
                    },
                    time_ms: now,
                    duration_ms: 0,
                    base,
                    delta,
                },
                bounce_factor: 0.4,
            },
            drawn: base,
            end_ms: now + 5000,
        });
    }

    /// The test's square-on-floor clip, standing in for the engine's
    /// mark_fragments: corners clamped to the floor plane.
    fn leave_mark(&mut self, at: Vec3, normal: Vec3, now: i32) {
        let Some(frame) = ImpactFrame::new(at, normal, (now % 360) as f32, 14.0) else {
            return;
        };
        let verts: Vec<_> = frame
            .corners()
            .iter()
            .map(|corner| {
                let mut clipped = *corner;
                if clipped[2] < 0.0 {
                    clipped[2] = 0.0;
                }
                frame.vertex(clipped, color_bytes([0.3, 0.3, 0.3, 1.0]))
            })
            .collect();
        self.marks.add(MarkPoly::new(
            ShaderHandle(11),
            now,
            4000,
            1000,
            true,
            [0.3, 0.3, 0.3, 1.0],
            &verts,
        ));
        self.marks_left += 1;
    }

    fn session_frame(&mut self, now: i32, frame_ms: i32) {
        let view_axis: [Vec3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let Self {
            pool,
            marks,
            world,
            scene,
            marks_left,
            puffs_drawn,
            ..
        } = self;
        pool.step(|effect, spawner| match effect {
            Effect::Puff {
                origin,
                curve,
                drawn_alpha,
            } => {
                if curve.expired(now) {
                    return false;
                }
                let fade = curve.sample(now);
                *drawn_alpha = fade_byte(fade, 0.85);
                let radius = ScaleCurve {
                    base: 8.0,
                    growth: 20.0,
                }
                .at(fade);
                emit_billboard(
                    scene,
                    ShaderHandle(5),
                    &Billboard {
                        origin: *origin,
                        half_width: radius,
                        half_height: radius,
                        rotation_deg: 0.0,
                        rgba: [255, 255, 255, *drawn_alpha],
                    },
                    &view_axis,
                );
                *puffs_drawn += 1;
                true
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
                    frame_ms,
                    &BounceParams::STOCK,
                    &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
                ) {
                    Ok(FragmentOutcome::Moved { origin }) => *drawn = origin,
                    Ok(FragmentOutcome::Bounced { trace, .. }) => {
                        // Leave a mark (game policy), via a helper
                        // inlined here for the borrow split.
                        if let Some(frame) = ImpactFrame::new(
                            trace.end_pos,
                            trace.plane.normal,
                            (now % 360) as f32,
                            14.0,
                        ) {
                            let verts: Vec<_> = frame
                                .corners()
                                .iter()
                                .map(|corner| {
                                    let mut clipped = *corner;
                                    if clipped[2] < 0.0 {
                                        clipped[2] = 0.0;
                                    }
                                    frame.vertex(clipped, color_bytes([0.3, 0.3, 0.3, 1.0]))
                                })
                                .collect();
                            marks.add(MarkPoly::new(
                                ShaderHandle(11),
                                now,
                                4000,
                                1000,
                                true,
                                [0.3, 0.3, 0.3, 1.0],
                                &verts,
                            ));
                            *marks_left += 1;
                        }
                    }
                    Ok(FragmentOutcome::Resting) => {}
                    Err(()) => unreachable!(),
                }
                true
            }
            Effect::Rocket {
                origin,
                velocity,
                end_ms,
            } => {
                if now >= *end_ms {
                    return false;
                }
                for i in 0..3 {
                    origin[i] += velocity[i] * (frame_ms as f32 * 0.001);
                }
                spawner.spawn(Effect::Puff {
                    origin: *origin,
                    curve: FadeCurve::fade_in_then_out(now, 150, now + 1200),
                    drawn_alpha: 0,
                });
                true
            }
            Effect::Rail { trail, end_ms } => {
                if now >= *end_ms {
                    return false;
                }
                trail.expire(now, 600);
                trail.emit(scene, ShaderHandle(6), [-200.0, -120.0, 50.0]);
                true
            }
        });
        self.marks.submit(now, &mut self.scene);
    }
}

#[test]
fn gib_shower_bounces_marks_and_rests() {
    let mut game = Game::session_begin(128);
    for _ in 0..24 {
        game.spawn_gib(0);
    }
    let mut saw_mark_poly = false;
    for frame in 1..=400 {
        let now = frame * 16;
        game.session_frame(now, 16);
        if game
            .scene
            .polys()
            .iter()
            .any(|(shader, _)| *shader == ShaderHandle(11))
        {
            saw_mark_poly = true;
        }
        game.scene.calls.clear();
    }
    assert!(game.marks_left > 0, "gibs left marks");
    assert!(saw_mark_poly, "marks were submitted");
    // Gibs removed at end time; marks faded and expired by now
    // (last mark at most 4000 ms after its bounce, well past).
    assert!(game.pool.is_empty());
    let mut scene = RecordingScene::new();
    assert_eq!(game.marks.submit(400 * 16 + 10_000, &mut scene), 0);
}

#[test]
fn smoke_trail_spawns_puffs_the_same_frame() {
    let mut game = Game::session_begin(256);
    game.pool.spawn(Effect::Rocket {
        origin: [0.0, 0.0, 80.0],
        velocity: [200.0, 0.0, 0.0],
        end_ms: 2000,
    });
    // Frame 1: the rocket spawns a puff, and the puff is drawn in
    // that same frame (children stepped in the same pass).
    game.session_frame(16, 16);
    assert_eq!(game.puffs_drawn, 1);
    let alphas: Vec<u8> = game
        .scene
        .polys()
        .iter()
        .filter(|(s, _)| *s == ShaderHandle(5))
        .map(|(_, verts)| verts[0].modulate[3])
        .collect();
    assert_eq!(alphas.len(), 1);
    // Stock byte for the fade-in curve at age 0: fade 0.
    assert_eq!(alphas[0], fade_byte(0.0, 0.85));
    for frame in 2..=60 {
        game.session_frame(frame * 16, 16);
    }
    assert!(game.puffs_drawn > 30);
}

#[test]
fn firefight_stays_bounded() {
    let mut game = Game::session_begin(64);
    let mut state = 0xf19e_u64;
    for frame in 1..=200 {
        let now = frame * 16;
        for _ in 0..25 {
            let origin = [
                lcg_f32(&mut state, -100.0, 100.0),
                lcg_f32(&mut state, -100.0, 100.0),
                lcg_f32(&mut state, 0.0, 100.0),
            ];
            game.pool.spawn(Effect::Puff {
                origin,
                curve: FadeCurve::linear(now, now + 3000),
                drawn_alpha: 0,
            });
        }
        game.session_frame(now, 16);
        assert!(game.pool.len() <= 64);
        // Frame output bounded by the pool plus marks.
        assert!(game.scene.polys().len() <= 64 + 128);
        game.scene.calls.clear();
        let _ = lcg(&mut state);
    }
}

#[test]
fn blended_effects_draw_back_to_front() {
    let mut game = Game::session_begin(64);
    let depths = [50.0f32, 300.0, 120.0, 300.0, 10.0, 200.0];
    for (i, depth) in depths.iter().enumerate() {
        game.pool.spawn(Effect::Puff {
            origin: [*depth, i as f32 * 10.0, 50.0],
            curve: FadeCurve::linear(0, 10_000),
            drawn_alpha: 0,
        });
    }
    // The game sorts puff origins back to front and draws in order.
    let origins: Vec<Vec3> = game
        .pool
        .iter()
        .map(|effect| match effect {
            Effect::Puff { origin, .. } => *origin,
            _ => unreachable!(),
        })
        .collect();
    game.order
        .sort_back_to_front(origins.iter().copied(), [0.0, 0.0, 50.0], [1.0, 0.0, 0.0]);
    let indices: Vec<usize> = game.order.indices().collect();
    // Farthest first; the two at 300 keep age order.
    assert_eq!(indices, [1, 3, 5, 2, 0, 4]);
}

#[test]
fn rail_ribbon_faces_the_camera() {
    let mut game = Game::session_begin(16);
    let mut trail = RibbonTrail::with_capacity(16);
    for i in 0..6 {
        trail.push(
            i * 16,
            RibbonPoint {
                origin: [i as f32 * 40.0, 0.0, 50.0],
                half_width: 3.0,
                rgba: [255; 4],
                u: i as f32 * 0.15625,
            },
        );
    }
    game.pool.spawn(Effect::Rail {
        trail,
        end_ms: 10_000,
    });
    game.session_frame(100, 16);
    let first: Vec<_> = game
        .scene
        .polys()
        .into_iter()
        .filter(|(s, _)| *s == ShaderHandle(6))
        .collect();
    assert_eq!(first.len(), 5);
    // From a second camera the strip re-faces: different vertices.
    let mut scene2 = RecordingScene::new();
    if let Effect::Rail { trail, .. } = game.pool.iter_mut().next().unwrap() {
        trail.emit(&mut scene2, ShaderHandle(6), [100.0, 300.0, 200.0]);
    }
    let second = scene2.polys();
    assert_eq!(second.len(), 5);
    assert_ne!(first[0].1[0].xyz, second[0].1[0].xyz);
    // Each quad's plane contains the segment direction (the strip
    // is view-aligned, not billboarded per point).
    for (_, verts) in &first {
        let edge = [
            verts[3].xyz[0] - verts[0].xyz[0],
            verts[3].xyz[1] - verts[0].xyz[1],
            verts[3].xyz[2] - verts[0].xyz[2],
        ];
        // Segment direction is +x; the long edge is mostly +x.
        assert!(edge[0] > 30.0, "edge {edge:?}");
    }
}

#[test]
fn session_end_drops_everything() {
    let mut game = Game::session_begin(64);
    for _ in 0..10 {
        game.spawn_gib(0);
    }
    game.leave_mark([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], 0);
    for frame in 1..=30 {
        game.session_frame(frame * 16, 16);
    }
    assert!(!game.pool.is_empty() || !game.marks.is_empty());
    game.session_end();
    assert!(game.pool.is_empty());
    assert!(game.marks.is_empty());
    game.scene.calls.clear();
    game.session_frame(10_000, 16);
    assert!(game.scene.calls.is_empty());
}

#[test]
fn crate_makes_no_scene_calls_of_its_own() {
    let mut game = Game::session_begin(64);
    for _ in 0..8 {
        game.spawn_gib(0);
    }
    game.pool.spawn(Effect::Rocket {
        origin: [0.0, 0.0, 80.0],
        velocity: [150.0, 0.0, 20.0],
        end_ms: 1500,
    });
    for frame in 1..=120 {
        game.session_frame(frame * 16, 16);
    }
    assert!(!game.scene.calls.is_empty());
    assert!(
        game.scene
            .calls
            .iter()
            .all(|call| matches!(call, SceneCall::Poly { .. })),
        "only add_poly from crate calls"
    );
}
