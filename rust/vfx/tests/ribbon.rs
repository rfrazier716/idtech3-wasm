//! Ribbons and trails.
//!
//! Oracle: `oracle_rail_core` transcribes `RB_SurfaceRailCore` and
//! `DoRailCore` (`engine/code/renderergl1/tr_surface.c`) for one
//! segment (side vector, spans and `t`), in f32. Stock vertex order
//! is start+, start-, end+, end-; the crate's fan order is
//! a+, a-, b-, b+, so the oracle's last two vertices swap.

mod common;

use common::{RecordingScene, lcg_f32, same_bits};
use vfx::{RibbonPoint, RibbonTrail, ShaderHandle, Vec3, emit_ribbon, ribbon_quad_count};

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: Vec3) -> Vec3 {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len == 0.0 {
        [0.0; 3]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// RB_SurfaceRailCore's side vector + DoRailCore's spans, in the
/// crate's fan order a+, a-, b-, b+.
fn oracle_rail_core(start: Vec3, end: Vec3, view_origin: Vec3, span_width: f32) -> [Vec3; 4] {
    let v1 = normalize(sub(start, view_origin));
    let v2 = normalize(sub(end, view_origin));
    let right = normalize(cross(v1, v2));
    let ma = |p: Vec3, s: f32| {
        [
            p[0] + s * right[0],
            p[1] + s * right[1],
            p[2] + s * right[2],
        ]
    };
    [
        ma(start, span_width),
        ma(start, -span_width),
        ma(end, -span_width),
        ma(end, span_width),
    ]
}

fn point(origin: Vec3, half_width: f32, u: f32) -> RibbonPoint {
    RibbonPoint {
        origin,
        half_width,
        rgba: [255, 128, 0, 255],
        u,
    }
}

#[test]
fn two_points_match_rail_core() {
    let mut state = 0x9a11_u64;
    for _ in 0..2000 {
        let view = [
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -200.0, 200.0),
        ];
        let start = [
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -200.0, 200.0),
            lcg_f32(&mut state, -200.0, 200.0),
        ];
        let end = [
            start[0] + lcg_f32(&mut state, -100.0, 100.0),
            start[1] + lcg_f32(&mut state, -100.0, 100.0),
            start[2] + lcg_f32(&mut state, -100.0, 100.0),
        ];
        let width = lcg_f32(&mut state, 0.5, 16.0);
        let len = {
            let d = sub(end, start);
            (d[0].powi(2) + d[1].powi(2) + d[2].powi(2)).sqrt()
        };
        let points = [point(start, width, 0.0), point(end, width, len / 256.0)];
        let mut scene = RecordingScene::new();
        let submitted = emit_ribbon(&mut scene, ShaderHandle(3), &points, view);
        let want = oracle_rail_core(start, end, view, width);
        if want.iter().all(|v| *v == start || *v == end) {
            continue; // degenerate side; covered elsewhere
        }
        assert_eq!(submitted, 1);
        let polys = scene.polys();
        assert_eq!(polys.len(), 1);
        let verts = &polys[0].1;
        assert_eq!(verts.len(), 4);
        for (vert, want_xyz) in verts.iter().zip(&want) {
            for i in 0..3 {
                // Four ulp at the scale of the inputs feeding this
                // coordinate: side normalization associates
                // differently, and cancellation can leave a small
                // coordinate carrying error from large inputs, so
                // the scale is not the coordinate alone. Measured
                // worst error over this sweep is exactly four ulp at
                // that scale, so the bound has no margin (three ulp
                // fails).
                let scale = want_xyz[i]
                    .abs()
                    .max(start[i].abs())
                    .max(end[i].abs())
                    .max(width)
                    .max(1.0);
                let ulp = f32::from_bits(scale.to_bits() + 1) - scale;
                assert!(
                    (vert.xyz[i] - want_xyz[i]).abs() <= 4.0 * ulp,
                    "{vert:?} vs {want_xyz:?} scale {scale} ulp {ulp}"
                );
            }
        }
        // t is 0 on the +side edge, 1 on the -side; s is the point u.
        assert_eq!(verts[0].st, [0.0, 0.0]);
        assert_eq!(verts[1].st, [0.0, 1.0]);
        assert_eq!(verts[2].st, [len / 256.0, 1.0]);
        assert_eq!(verts[3].st, [len / 256.0, 0.0]);
    }
}

#[test]
fn consecutive_quads_share_edges() {
    let mut state = 0x5ea1_u64;
    for _ in 0..200 {
        let count = 3 + (common::lcg(&mut state) % 20) as usize;
        let mut origin = [0.0f32; 3];
        let points: Vec<RibbonPoint> = (0..count)
            .map(|i| {
                origin[0] += lcg_f32(&mut state, 5.0, 30.0);
                origin[1] += lcg_f32(&mut state, -20.0, 20.0);
                origin[2] += lcg_f32(&mut state, -10.0, 10.0);
                point(origin, lcg_f32(&mut state, 1.0, 8.0), i as f32 * 0.25)
            })
            .collect();
        let mut scene = RecordingScene::new();
        let submitted = emit_ribbon(&mut scene, ShaderHandle(1), &points, [0.0, -300.0, 50.0]);
        assert_eq!(submitted, count - 1);
        let polys = scene.polys();
        for pair in polys.windows(2) {
            let (a, b) = (&pair[0].1, &pair[1].1);
            // Quad i's b+ (index 3) and b- (index 2) are quad i+1's
            // a+ (0) and a- (1), bit for bit.
            assert!(same_bits(&a[3..4], &b[0..1]));
            assert!(same_bits(&a[2..3], &b[1..2]));
        }
    }
}

#[test]
fn fan_order_and_attributes() {
    let points = [
        RibbonPoint {
            origin: [0.0, 0.0, 0.0],
            half_width: 2.0,
            rgba: [10, 0, 0, 255],
            u: 0.25,
        },
        RibbonPoint {
            origin: [100.0, 0.0, 0.0],
            half_width: 4.0,
            rgba: [20, 0, 0, 255],
            u: 0.75,
        },
    ];
    let mut scene = RecordingScene::new();
    // View from -y: side is cross(point-view, tangent) normalized.
    emit_ribbon(&mut scene, ShaderHandle(9), &points, [50.0, -100.0, 0.0]);
    let polys = scene.polys();
    let verts = &polys[0].1;
    assert_eq!(polys[0].0, ShaderHandle(9));
    assert_eq!(verts[0].st, [0.25, 0.0]);
    assert_eq!(verts[1].st, [0.25, 1.0]);
    assert_eq!(verts[2].st, [0.75, 1.0]);
    assert_eq!(verts[3].st, [0.75, 0.0]);
    assert_eq!(verts[0].modulate, [10, 0, 0, 255]);
    assert_eq!(verts[1].modulate, [10, 0, 0, 255]);
    assert_eq!(verts[2].modulate, [20, 0, 0, 255]);
    assert_eq!(verts[3].modulate, [20, 0, 0, 255]);
    // a+ and a- straddle the first point along the side.
    let mid = [
        (verts[0].xyz[0] + verts[1].xyz[0]) / 2.0,
        (verts[0].xyz[1] + verts[1].xyz[1]) / 2.0,
        (verts[0].xyz[2] + verts[1].xyz[2]) / 2.0,
    ];
    assert_eq!(mid, [0.0, 0.0, 0.0]);
}

#[test]
fn degenerate_sides_borrow_neighbours() {
    // Middle point repeated: its tangent is the central difference,
    // still valid; make a truly degenerate case with the view on the
    // line through all points.
    let on_line = [
        point([10.0, 0.0, 0.0], 2.0, 0.0),
        point([20.0, 0.0, 0.0], 2.0, 0.5),
        point([30.0, 0.0, 0.0], 2.0, 1.0),
    ];
    let mut scene = RecordingScene::new();
    // View at the origin, looking down +x: every side is degenerate.
    assert_eq!(
        emit_ribbon(&mut scene, ShaderHandle(1), &on_line, [0.0; 3]),
        0
    );
    assert!(scene.calls.is_empty());

    // First point on the view line, later points off it: the first
    // borrows the nearest later valid side and still emits.
    let mixed = [
        point([10.0, 0.0, 0.0], 2.0, 0.0),
        point([20.0, 10.0, 0.0], 2.0, 0.5),
        point([30.0, 10.0, 0.0], 2.0, 1.0),
    ];
    let mut scene = RecordingScene::new();
    let submitted = emit_ribbon(&mut scene, ShaderHandle(1), &mixed, [0.0; 3]);
    assert_eq!(submitted, 2);
    for (_, verts) in scene.polys() {
        for vert in verts {
            assert!(vert.xyz.iter().all(|c| c.is_finite()));
        }
    }

    // Repeated point in the middle.
    let repeated = [
        point([0.0, 0.0, 0.0], 2.0, 0.0),
        point([50.0, 0.0, 0.0], 2.0, 0.5),
        point([50.0, 0.0, 0.0], 2.0, 0.5),
        point([100.0, 0.0, 0.0], 2.0, 1.0),
    ];
    let mut scene = RecordingScene::new();
    let submitted = emit_ribbon(&mut scene, ShaderHandle(1), &repeated, [50.0, -100.0, 0.0]);
    assert_eq!(submitted, 3);
}

#[test]
fn short_ribbons_emit_nothing() {
    let mut scene = RecordingScene::new();
    assert_eq!(emit_ribbon(&mut scene, ShaderHandle(1), &[], [0.0; 3]), 0);
    assert_eq!(
        emit_ribbon(
            &mut scene,
            ShaderHandle(1),
            &[point([0.0; 3], 1.0, 0.0)],
            [0.0; 3]
        ),
        0
    );
    assert!(scene.calls.is_empty());
    assert_eq!(ribbon_quad_count(0), 0);
    assert_eq!(ribbon_quad_count(1), 0);
    assert_eq!(ribbon_quad_count(2), 1);
    assert_eq!(ribbon_quad_count(10), 9);
}

#[test]
fn trail_is_bounded_oldest_first() {
    let mut trail = RibbonTrail::with_capacity(3);
    for i in 0..5 {
        trail.push(i * 100, point([i as f32, 0.0, 0.0], 1.0, i as f32));
    }
    assert_eq!(trail.len(), 3);
    assert_eq!(trail.capacity(), 3);
    let origins: Vec<f32> = trail.points_mut().iter().map(|p| p.origin[0]).collect();
    assert_eq!(origins, [2.0, 3.0, 4.0]);
    assert_eq!(trail.times(), [200, 300, 400]);
    let mut empty = RibbonTrail::with_capacity(0);
    empty.push(0, point([0.0; 3], 1.0, 0.0));
    assert!(empty.is_empty());
}

#[test]
fn trail_expires_by_age() {
    let mut trail = RibbonTrail::with_capacity(8);
    for i in 0..5 {
        trail.push(i * 100, point([i as f32, 0.0, 0.0], 1.0, 0.0));
    }
    trail.expire(450, 200);
    // Ages 450, 350, 250 dropped; 150 and 50 kept.
    assert_eq!(trail.times(), [300, 400]);
    trail.expire(600, 200);
    assert_eq!(trail.times(), [400]);
    // Across i32 wrap.
    let mut wrapped = RibbonTrail::with_capacity(4);
    wrapped.push(i32::MAX - 50, point([0.0; 3], 1.0, 0.0));
    wrapped.push(i32::MIN + 50, point([1.0; 3], 1.0, 0.0));
    wrapped.expire(i32::MIN + 100, 120);
    assert_eq!(wrapped.len(), 1);
    assert_eq!(wrapped.times(), [i32::MIN + 50]);
}

#[test]
fn trail_emit_equals_emit_ribbon() {
    let mut trail = RibbonTrail::with_capacity(8);
    let points: Vec<RibbonPoint> = (0..5)
        .map(|i| {
            point(
                [i as f32 * 20.0, (i as f32).powi(2), 0.0],
                2.0,
                i as f32 * 0.1,
            )
        })
        .collect();
    for (i, p) in points.iter().enumerate() {
        trail.push(i as i32 * 16, *p);
    }
    let view = [40.0, -100.0, 30.0];
    let mut scene_a = RecordingScene::new();
    let count_a = trail.emit(&mut scene_a, ShaderHandle(5), view);
    let mut scene_b = RecordingScene::new();
    let count_b = emit_ribbon(&mut scene_b, ShaderHandle(5), &points, view);
    assert_eq!(count_a, count_b);
    assert_eq!(scene_a.polys().len(), scene_b.polys().len());
    for (a, b) in scene_a.polys().iter().zip(scene_b.polys()) {
        assert_eq!(a.0, b.0);
        assert!(same_bits(&a.1, &b.1));
    }
}
