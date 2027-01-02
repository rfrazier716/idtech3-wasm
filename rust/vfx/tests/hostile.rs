//! Hostile inputs never panic: extreme capacities, NaN geometry,
//! wrapping times and degenerate parameters answer something
//! defined instead.

mod common;

use common::RecordingScene;
use contracts::{HitEntity, Plane};
use vfx::{
    Billboard, BounceParams, DepthOrder, EffectPool, FadeCurve, FragmentMotion, ImpactFrame,
    MarkPoly, MarkPool, RibbonPoint, RibbonTrail, ScaleCurve, ShaderHandle, TraceResult,
    Trajectory, TrajectoryKind, billboard_quad, emit_ribbon, fade_byte, step_fragment,
};

#[test]
fn hostile_inputs_do_not_panic() {
    // Huge capacities: reservation fails soft, pools still work.
    let mut pool: EffectPool<i32> = EffectPool::with_capacity(usize::MAX);
    assert_eq!(pool.spawn(1), None);
    assert_eq!(pool.len(), 1);
    let mut marks = MarkPool::with_capacity(usize::MAX);
    marks.add(MarkPoly::new(
        ShaderHandle(1),
        i32::MIN,
        i32::MAX,
        i32::MAX,
        true,
        [f32::NAN; 4],
        &[],
    ));
    let mut scene = RecordingScene::new();
    marks.submit(i32::MAX, &mut scene);
    let mut trail = RibbonTrail::with_capacity(usize::MAX);
    trail.push(
        i32::MIN,
        RibbonPoint {
            origin: [f32::NAN; 3],
            half_width: f32::INFINITY,
            rgba: [0; 4],
            u: f32::NAN,
        },
    );
    trail.expire(i32::MAX, i32::MIN);
    let mut order = DepthOrder::with_capacity(usize::MAX);
    order.sort_back_to_front([[f32::NAN; 3], [f32::INFINITY; 3]], [f32::NAN; 3], [0.0; 3]);
    assert_eq!(order.indices().len(), 2);

    // NaN geometry.
    let quad = billboard_quad(
        &Billboard {
            origin: [f32::NAN; 3],
            half_width: f32::INFINITY,
            half_height: -1.0,
            rotation_deg: f32::NAN,
            rgba: [0; 4],
        },
        &[[0.0; 3]; 3],
    );
    assert_eq!(quad.len(), 4);
    let nan_points = [
        RibbonPoint {
            origin: [f32::NAN; 3],
            half_width: 1.0,
            rgba: [0; 4],
            u: 0.0,
        },
        RibbonPoint {
            origin: [f32::INFINITY; 3],
            half_width: 1.0,
            rgba: [0; 4],
            u: 1.0,
        },
    ];
    let mut scene = RecordingScene::new();
    emit_ribbon(&mut scene, ShaderHandle(1), &nan_points, [f32::NAN; 3]);

    // Degenerate curves and bytes.
    let curve = FadeCurve {
        start_ms: i32::MAX,
        fade_in_ms: i32::MAX,
        fade_out_ms: i32::MAX,
        end_ms: i32::MIN,
    };
    for now in [i32::MIN, 0, i32::MAX] {
        let c = curve.sample(now);
        assert!((0.0..=1.0).contains(&c));
        let _ = curve.expired(now);
    }
    assert_eq!(fade_byte(f32::NAN, f32::NAN), 0);
    let _ = ScaleCurve {
        base: f32::INFINITY,
        growth: f32::NAN,
    }
    .at(f32::NAN);

    // Fragment with a NaN fraction and hostile frame time.
    let mut frag = FragmentMotion {
        pos: Trajectory {
            kind: TrajectoryKind::Gravity {
                accel: [0.0, 0.0, -800.0],
            },
            time_ms: i32::MAX - 10,
            duration_ms: 0,
            base: [0.0, 0.0, 100.0],
            delta: [0.0, 0.0, -100.0],
        },
        bounce_factor: f32::NAN,
    };
    let drawn = frag.pos.base;
    let _ = step_fragment(
        &mut frag,
        drawn,
        i32::MIN + 10,
        i32::MIN,
        &BounceParams {
            up: [f32::NAN; 3],
            rest_speed: f32::NAN,
        },
        &mut |_, e| {
            Ok::<_, ()>(TraceResult {
                all_solid: false,
                start_solid: false,
                fraction: f32::NAN,
                end_pos: e,
                plane: Plane {
                    normal: [0.0, 0.0, 1.0],
                    dist: 0.0,
                    kind: 2,
                    signbits: 0,
                },
                surface_flags: 0,
                contents: 1,
                entity: HitEntity::World,
            })
        },
    );

    // Impact frame extremes.
    // Length overflow/underflow in normalize answers None, defined.
    assert!(ImpactFrame::new([0.0; 3], [1e30, 0.0, 0.0], f32::INFINITY, 1e30).is_none());
    assert!(ImpactFrame::new([0.0; 3], [1e-30, 0.0, 0.0], 0.0, 1e-30).is_none());
    assert!(ImpactFrame::new([0.0; 3], [1e10, 0.0, 0.0], f32::INFINITY, 1e10).is_some());
}
