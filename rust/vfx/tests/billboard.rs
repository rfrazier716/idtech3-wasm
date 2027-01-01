//! Billboards.
//!
//! Oracles: `oracle_sprite` transcribes `RB_SurfaceSprite` and
//! `RB_AddQuadStampExt` (`engine/code/renderergl1/tr_surface.c`) with
//! `sin`/`cos` in f64 as the native renderer runs them (xyz within
//! 1e-5 when rotated, since the crate uses deterministic-math trig;
//! bit for bit at rotation 0).

mod common;

use common::{RecordingScene, SceneCall, lcg_f32, same_bits};
use vfx::{Billboard, SceneVertex, ShaderHandle, Vec3, billboard_quad, emit_billboard};

fn scale(v: Vec3, s: f32) -> Vec3 {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

/// RB_SurfaceSprite (left/up, roll) + RB_AddQuadStampExt (corners,
/// st), with separate half extents.
fn oracle_sprite(b: &Billboard, axis: &[Vec3; 3]) -> [SceneVertex; 4] {
    let (left, up) = if b.rotation_deg == 0.0 {
        (scale(axis[1], b.half_width), scale(axis[2], b.half_height))
    } else {
        let ang = std::f32::consts::PI * b.rotation_deg / 180.0;
        let s = (ang as f64).sin() as f32;
        let c = (ang as f64).cos() as f32;
        (
            ma(scale(axis[1], c * b.half_width), -s * b.half_width, axis[2]),
            ma(
                scale(axis[2], c * b.half_height),
                s * b.half_height,
                axis[1],
            ),
        )
    };
    let o = b.origin;
    let vert = |xyz: Vec3, st: [f32; 2]| SceneVertex {
        xyz,
        st,
        modulate: b.rgba,
    };
    [
        vert(
            [
                o[0] + left[0] + up[0],
                o[1] + left[1] + up[1],
                o[2] + left[2] + up[2],
            ],
            [0.0, 0.0],
        ),
        vert(
            [
                o[0] - left[0] + up[0],
                o[1] - left[1] + up[1],
                o[2] - left[2] + up[2],
            ],
            [1.0, 0.0],
        ),
        vert(
            [
                o[0] - left[0] - up[0],
                o[1] - left[1] - up[1],
                o[2] - left[2] - up[2],
            ],
            [1.0, 1.0],
        ),
        vert(
            [
                o[0] + left[0] - up[0],
                o[1] + left[1] - up[1],
                o[2] + left[2] - up[2],
            ],
            [0.0, 1.0],
        ),
    ]
}

fn seeded_axis(state: &mut u64) -> [Vec3; 3] {
    // A random-ish orthonormal frame from a seeded forward vector.
    let f = [
        lcg_f32(state, -1.0, 1.0),
        lcg_f32(state, -1.0, 1.0),
        lcg_f32(state, -1.0, 1.0),
    ];
    let len = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2]).sqrt();
    let f = scale(f, 1.0 / len);
    let helper = if f[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let left_raw = [
        helper[1] * f[2] - helper[2] * f[1],
        helper[2] * f[0] - helper[0] * f[2],
        helper[0] * f[1] - helper[1] * f[0],
    ];
    let llen = (left_raw[0].powi(2) + left_raw[1].powi(2) + left_raw[2].powi(2)).sqrt();
    let left = scale(left_raw, 1.0 / llen);
    let up = [
        f[1] * left[2] - f[2] * left[1],
        f[2] * left[0] - f[0] * left[2],
        f[0] * left[1] - f[1] * left[0],
    ];
    [f, left, up]
}

fn seeded_billboard(state: &mut u64, rotation_deg: f32) -> Billboard {
    Billboard {
        origin: [
            lcg_f32(state, -500.0, 500.0),
            lcg_f32(state, -500.0, 500.0),
            lcg_f32(state, -500.0, 500.0),
        ],
        half_width: lcg_f32(state, 0.0, 64.0),
        half_height: lcg_f32(state, 0.0, 64.0),
        rotation_deg,
        rgba: [10, 20, 30, 40],
    }
}

#[test]
fn unrotated_sprite_matches_stock_bits() {
    let mut state = 0xb111_u64;
    for _ in 0..5000 {
        let axis = seeded_axis(&mut state);
        let b = seeded_billboard(&mut state, 0.0);
        let got = billboard_quad(&b, &axis);
        let want = oracle_sprite(&b, &axis);
        assert!(same_bits(&got, &want), "{b:?} {axis:?}");
    }
}

#[test]
fn rotated_sprite_matches_stock() {
    let mut state = 0x807a7e_u64;
    for _ in 0..5000 {
        let axis = seeded_axis(&mut state);
        let rotation = lcg_f32(&mut state, -720.0, 720.0);
        let b = seeded_billboard(&mut state, rotation);
        let got = billboard_quad(&b, &axis);
        let want = oracle_sprite(&b, &axis);
        for (g, w) in got.iter().zip(&want) {
            for i in 0..3 {
                assert!(
                    (g.xyz[i] - w.xyz[i]).abs() <= 1e-5,
                    "{b:?} corner {g:?} vs {w:?}"
                );
            }
            assert_eq!(g.st, w.st);
            assert_eq!(g.modulate, w.modulate);
        }
    }
}

#[test]
fn width_and_height_are_independent() {
    let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let b = Billboard {
        origin: [100.0, 200.0, 300.0],
        half_width: 10.0,
        half_height: 3.0,
        rotation_deg: 0.0,
        rgba: [255; 4],
    };
    let quad = billboard_quad(&b, &axis);
    // +left+up, -left+up, -left-up, +left-up.
    assert_eq!(quad[0].xyz, [100.0, 210.0, 303.0]);
    assert_eq!(quad[1].xyz, [100.0, 190.0, 303.0]);
    assert_eq!(quad[2].xyz, [100.0, 190.0, 297.0]);
    assert_eq!(quad[3].xyz, [100.0, 210.0, 297.0]);
}

#[test]
fn emit_submits_one_poly_of_four() {
    let axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let b = Billboard {
        origin: [1.0, 2.0, 3.0],
        half_width: 4.0,
        half_height: 5.0,
        rotation_deg: 30.0,
        rgba: [1, 2, 3, 4],
    };
    let mut scene = RecordingScene::new();
    emit_billboard(&mut scene, ShaderHandle(7), &b, &axis);
    assert_eq!(scene.calls.len(), 1);
    match &scene.calls[0] {
        SceneCall::Poly { shader, verts } => {
            assert_eq!(*shader, ShaderHandle(7));
            assert!(same_bits(verts, &billboard_quad(&b, &axis)));
        }
        other => panic!("expected one poly, got {other:?}"),
    }
}

#[test]
fn faces_the_camera() {
    let mut state = 0xface_u64;
    for _ in 0..1000 {
        let axis = seeded_axis(&mut state);
        let rotation = lcg_f32(&mut state, -360.0, 360.0);
        let b = seeded_billboard(&mut state, rotation);
        let quad = billboard_quad(&b, &axis);
        // Edge vectors along the quad; their cross product is the
        // normal, parallel to view forward.
        let e1 = [
            quad[1].xyz[0] - quad[0].xyz[0],
            quad[1].xyz[1] - quad[0].xyz[1],
            quad[1].xyz[2] - quad[0].xyz[2],
        ];
        let e2 = [
            quad[3].xyz[0] - quad[0].xyz[0],
            quad[3].xyz[1] - quad[0].xyz[1],
            quad[3].xyz[2] - quad[0].xyz[2],
        ];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let nlen = (n[0].powi(2) + n[1].powi(2) + n[2].powi(2)).sqrt();
        if nlen == 0.0 {
            continue;
        }
        let dot = (n[0] * axis[0][0] + n[1] * axis[0][1] + n[2] * axis[0][2]) / nlen;
        assert!(dot.abs() > 0.9999, "normal not parallel: dot {dot}");
    }
}
