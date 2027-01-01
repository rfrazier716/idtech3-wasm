//! Wall decals.
//!
//! Oracles: `OracleMarks` transcribes `CG_InitMarkPolys`,
//! `CG_AllocMark`, `CG_FreeMarkPoly` and `CG_AddMarks`
//! (`engine/code/cgame/cg_marks.c`) over an index array, with
//! lifetime/fade as parameters, minus the energy-shader arm (that
//! arm is exercised as a game hook in `energy_rule_is_a_game_hook`);
//! `oracle_impact_frame` transcribes `CG_ImpactMark`'s axis, corner,
//! projection and `st` math with `PerpendicularVector` and
//! `RotatePointAroundVector` (`engine/code/qcommon/q_math.c`), in
//! f32 with std trig (the crate uses deterministic-math; 1e-5).

mod common;

use common::{RecordingScene, lcg, lcg_f32};
use vfx::{ImpactFrame, MarkPoly, MarkPool, SceneVertex, ShaderHandle, Vec3, color_bytes};

fn vert(x: f32, rgba: [u8; 4]) -> SceneVertex {
    SceneVertex {
        xyz: [x, 0.0, 0.0],
        st: [0.0, 0.0],
        modulate: rgba,
    }
}

fn mark(id: i32, created: i32, lifetime: i32, fade: i32, alpha_fade: bool) -> MarkPoly {
    MarkPoly::new(
        ShaderHandle(id),
        created,
        lifetime,
        fade,
        alpha_fade,
        [1.0, 0.5, 0.25, 1.0],
        &[vert(id as f32, [255, 127, 63, 255])],
    )
}

/// Stock mark lists over indices; slot `capacity` is the sentinel.
#[allow(clippy::type_complexity)]
struct OracleMarks {
    capacity: usize,
    next: Vec<Option<usize>>,
    prev: Vec<Option<usize>>,
    free_head: Option<usize>,
    // (id, created, lifetime, fade, alpha_fade)
    values: Vec<Option<(i32, i32, i32, i32, bool)>>,
}

#[allow(clippy::needless_range_loop)]
impl OracleMarks {
    fn new(capacity: usize) -> Self {
        let mut next = vec![None; capacity + 1];
        for i in 0..capacity.saturating_sub(1) {
            next[i] = Some(i + 1);
        }
        next[capacity] = Some(capacity);
        let mut prev = vec![None; capacity + 1];
        prev[capacity] = Some(capacity);
        Self {
            capacity,
            next,
            prev,
            free_head: if capacity > 0 { Some(0) } else { None },
            values: vec![None; capacity + 1],
        }
    }

    fn free(&mut self, le: usize) {
        let prev = self.prev[le].unwrap();
        let next = self.next[le].unwrap();
        self.next[prev] = Some(next);
        self.prev[next] = Some(prev);
        self.next[le] = self.free_head;
        self.prev[le] = None;
        self.values[le] = None;
        self.free_head = Some(le);
    }

    /// CG_AllocMark: full pool frees the oldest group first.
    fn alloc(&mut self, value: (i32, i32, i32, i32, bool)) {
        if self.free_head.is_none() {
            let time = self.values[self.prev[self.capacity].unwrap()].unwrap().1;
            while self.prev[self.capacity] != Some(self.capacity)
                && self.values[self.prev[self.capacity].unwrap()].unwrap().1 == time
            {
                let oldest = self.prev[self.capacity].unwrap();
                self.free(oldest);
            }
        }
        let le = self.free_head.unwrap();
        self.free_head = self.next[le];
        self.values[le] = Some(value);
        let head = self.next[self.capacity].unwrap();
        self.next[le] = Some(head);
        self.prev[le] = Some(self.capacity);
        self.prev[head] = Some(le);
        self.next[self.capacity] = Some(le);
    }

    /// CG_AddMarks walk: newest first, expiry strictly after
    /// lifetime. Answers submitted ids in order.
    fn add_marks(&mut self, now: i32) -> Vec<i32> {
        let mut submitted = Vec::new();
        let mut mp = self.next[self.capacity].unwrap();
        while mp != self.capacity {
            let next = self.next[mp].unwrap();
            let (id, created, lifetime, _, _) = self.values[mp].unwrap();
            if now.wrapping_sub(created) > lifetime {
                self.free(mp);
            } else {
                submitted.push(id);
            }
            mp = next;
        }
        submitted
    }

    fn live_oldest_first(&self) -> Vec<i32> {
        let mut out = Vec::new();
        let mut le = self.prev[self.capacity].unwrap();
        while le != self.capacity {
            out.push(self.values[le].unwrap().0);
            le = self.prev[le].unwrap();
        }
        out
    }
}

#[test]
fn seeded_impacts_match_stock_pool() {
    for capacity in [256usize, 8, 3] {
        let mut pool = MarkPool::with_capacity(capacity);
        let mut oracle = OracleMarks::new(capacity);
        let mut state = 0x9a2c_u64 ^ capacity as u64;
        let mut next_id = 0i32;
        let mut now = 0i32;
        for _frame in 0..300 {
            now += 16 + (lcg(&mut state) % 200) as i32;
            // One impact: 1-4 fragments sharing a created time.
            let fragments = 1 + (lcg(&mut state) % 4) as usize;
            for _ in 0..fragments {
                let lifetime = 1000 + (lcg(&mut state) % 9000) as i32;
                pool.add(mark(next_id, now, lifetime, 1000, next_id % 2 == 0));
                oracle.alloc((next_id, now, lifetime, 1000, next_id % 2 == 0));
                next_id += 1;
            }
            let mut scene = RecordingScene::new();
            let submitted = pool.submit(now, &mut scene);
            let want = oracle.add_marks(now);
            assert_eq!(submitted, want.len(), "capacity {capacity} now {now}");
            let got: Vec<i32> = scene.polys().iter().map(|(s, _)| s.0).collect();
            assert_eq!(got, want, "capacity {capacity} now {now}");
            let live: Vec<i32> = pool.iter().map(|m| m.shader.0).collect();
            assert_eq!(live, oracle.live_oldest_first(), "capacity {capacity}");
            assert!(pool.len() <= capacity);
        }
    }
}

#[test]
fn full_pool_evicts_the_oldest_impact_group() {
    let mut pool = MarkPool::with_capacity(5);
    // Oldest group: three marks at t=100, then two at t=200.
    for id in 0..3 {
        assert_eq!(pool.add(mark(id, 100, 10_000, 1000, true)), 0);
    }
    for id in 3..5 {
        assert_eq!(pool.add(mark(id, 200, 10_000, 1000, true)), 0);
    }
    // Full: adding evicts all three t=100 marks.
    assert_eq!(pool.add(mark(5, 300, 10_000, 1000, true)), 3);
    let live: Vec<i32> = pool.iter().map(|m| m.shader.0).collect();
    assert_eq!(live, [3, 4, 5]);
    // Zero capacity stores nothing.
    let mut empty = MarkPool::with_capacity(0);
    assert_eq!(empty.add(mark(0, 0, 1000, 100, true)), 0);
    assert!(empty.is_empty());
}

#[test]
fn fade_matches_stock_bytes() {
    let mut state = 0xfade_u64;
    for _ in 0..5000 {
        let lifetime = 2000 + (lcg(&mut state) % 8000) as i32;
        let fade_ms = 100 + (lcg(&mut state) % 1900) as i32;
        // Remaining life inside the fade window.
        let remaining = (lcg(&mut state) % fade_ms as u64) as i32;
        let created = 10_000;
        let now = created + lifetime - remaining;
        for alpha_fade in [true, false] {
            let mut pool = MarkPool::with_capacity(4);
            pool.add(mark(1, created, lifetime, fade_ms, alpha_fade));
            let mut scene = RecordingScene::new();
            assert_eq!(pool.submit(now, &mut scene), 1);
            let modulate = scene.polys()[0].1[0].modulate;
            // Stock: fade = 255 * t / MARK_FADE_TIME (integer).
            let fade = 255 * remaining / fade_ms;
            if alpha_fade {
                assert_eq!(modulate[3], fade as u8, "alpha fade {remaining}/{fade_ms}");
                assert_eq!(&modulate[..3], &[255, 127, 63]);
            } else {
                assert_eq!(modulate[0], (1.0f32 * fade as f32) as u8);
                assert_eq!(modulate[1], (0.5f32 * fade as f32) as u8);
                assert_eq!(modulate[2], (0.25f32 * fade as f32) as u8);
                assert_eq!(modulate[3], 255);
            }
        }
    }
}

#[test]
fn expires_strictly_after_lifetime() {
    let mut pool = MarkPool::with_capacity(4);
    pool.add(mark(1, 1000, 10_000, 1000, true));
    let mut scene = RecordingScene::new();
    // now - created == lifetime: still submits, fade 0.
    assert_eq!(pool.submit(11_000, &mut scene), 1);
    assert_eq!(scene.polys()[0].1[0].modulate[3], 0);
    scene.calls.clear();
    assert_eq!(pool.submit(11_001, &mut scene), 0);
    assert!(pool.is_empty());
    // Across i32 wrap.
    let mut wrapped = MarkPool::with_capacity(4);
    wrapped.add(mark(2, i32::MAX - 100, 500, 100, true));
    let mut scene = RecordingScene::new();
    assert_eq!(wrapped.submit(i32::MIN + 399, &mut scene), 1);
    assert_eq!(wrapped.submit(i32::MIN + 400, &mut scene), 0);
}

#[test]
fn submits_newest_first() {
    let mut pool = MarkPool::with_capacity(8);
    for id in 0..5 {
        pool.add(mark(id, id * 100, 10_000, 1000, true));
    }
    let mut scene = RecordingScene::new();
    assert_eq!(pool.submit(500, &mut scene), 5);
    let ids: Vec<i32> = scene.polys().iter().map(|(s, _)| s.0).collect();
    assert_eq!(ids, [4, 3, 2, 1, 0]);
    for (_, verts) in scene.polys() {
        assert_eq!(verts.len(), 1);
    }
}

#[test]
fn long_polygons_truncate_to_ten() {
    let points: Vec<SceneVertex> = (0..14).map(|i| vert(i as f32, [255; 4])).collect();
    let stored = MarkPoly::new(ShaderHandle(1), 0, 10_000, 1000, true, [1.0; 4], &points);
    assert_eq!(stored.verts().len(), 10);
    assert_eq!(stored.verts()[9].xyz[0], 9.0);
    let mut pool = MarkPool::with_capacity(2);
    pool.add(stored);
    let mut scene = RecordingScene::new();
    pool.submit(0, &mut scene);
    assert_eq!(scene.polys()[0].1.len(), 10);
}

#[test]
fn fade_never_divides_by_zero() {
    for fade_ms in [0, -1, i32::MIN] {
        let mut pool = MarkPool::with_capacity(2);
        pool.add(mark(1, 0, 1000, fade_ms, true));
        let mut scene = RecordingScene::new();
        assert_eq!(pool.submit(999, &mut scene), 1);
        assert_eq!(scene.polys()[0].1[0].modulate, [255, 127, 63, 255]);
    }
}

#[test]
fn energy_rule_is_a_game_hook() {
    // Stock energy arm: fade = 450 - 450 * ((now - created) / 3000),
    // clamped, applied to rgb when fade < 255 and modulate[0] != 0.
    let created = 0;
    let now = 2000;
    let mut pool = MarkPool::with_capacity(4);
    pool.add(MarkPoly::new(
        ShaderHandle(7),
        created,
        10_000,
        1000,
        false,
        [1.0, 0.5, 0.25, 1.0],
        &[vert(0.0, [255, 127, 63, 255])],
    ));
    for mark in pool.iter_mut() {
        let mut fade = 450 - (450.0f32 * ((now - mark.created_ms) as f32 / 3000.0)) as i32;
        if fade < 255 {
            if fade < 0 {
                fade = 0;
            }
            if mark.verts()[0].modulate[0] != 0 {
                let color = mark.color;
                for vert in mark.verts_mut() {
                    vert.modulate[0] = (color[0] * fade as f32) as u8;
                    vert.modulate[1] = (color[1] * fade as f32) as u8;
                    vert.modulate[2] = (color[2] * fade as f32) as u8;
                }
            }
        }
    }
    let mut scene = RecordingScene::new();
    pool.submit(now, &mut scene);
    // fade = 450 - 300 = 150.
    assert_eq!(scene.polys()[0].1[0].modulate, [150, 75, 37, 255]);
}

// --- Impact frame oracle: q_math.c transcriptions with std trig. ---

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: Vec3) -> Vec3 {
    let len = dot(v, v).sqrt();
    if len == 0.0 {
        [0.0; 3]
    } else {
        let ilength = 1.0 / len;
        [v[0] * ilength, v[1] * ilength, v[2] * ilength]
    }
}

#[allow(clippy::needless_range_loop)]
fn oracle_perpendicular(src: Vec3) -> Vec3 {
    let mut pos = 0usize;
    let mut minelem = 1.0f32;
    for i in 0..3 {
        if src[i].abs() < minelem {
            pos = i;
            minelem = src[i].abs();
        }
    }
    let mut temp = [0.0f32; 3];
    temp[pos] = 1.0;
    // ProjectPointOnPlane.
    let inv_denom = 1.0 / dot(src, src);
    let d = dot(src, temp) * inv_denom;
    let n = [src[0] * inv_denom, src[1] * inv_denom, src[2] * inv_denom];
    normalize([temp[0] - d * n[0], temp[1] - d * n[1], temp[2] - d * n[2]])
}

fn oracle_rotate(dir: Vec3, point: Vec3, degrees: f32) -> Vec3 {
    let vf = dir;
    let vr = oracle_perpendicular(dir);
    let vup = cross(vr, vf);
    let m = [
        [vr[0], vup[0], vf[0]],
        [vr[1], vup[1], vf[1]],
        [vr[2], vup[2], vf[2]],
    ];
    let im = [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ];
    let rad = degrees * std::f32::consts::PI / 180.0;
    let (s, c) = ((rad as f64).sin() as f32, (rad as f64).cos() as f32);
    let zrot = [[c, s, 0.0], [-s, c, 0.0], [0.0, 0.0, 1.0]];
    let multiply = |a: [[f32; 3]; 3], b: [[f32; 3]; 3]| {
        let mut out = [[0.0f32; 3]; 3];
        for i in 0..3 {
            for j in 0..3 {
                out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
            }
        }
        out
    };
    let rot = multiply(multiply(m, zrot), im);
    [
        rot[0][0] * point[0] + rot[0][1] * point[1] + rot[0][2] * point[2],
        rot[1][0] * point[0] + rot[1][1] * point[1] + rot[1][2] * point[2],
        rot[2][0] * point[0] + rot[2][1] * point[1] + rot[2][2] * point[2],
    ]
}

#[test]
fn impact_frame_matches_stock() {
    let mut state = 0x19ac7_u64;
    for _ in 0..3000 {
        let origin = [
            lcg_f32(&mut state, -500.0, 500.0),
            lcg_f32(&mut state, -500.0, 500.0),
            lcg_f32(&mut state, -500.0, 500.0),
        ];
        let dir = [
            lcg_f32(&mut state, -1.0, 1.0),
            lcg_f32(&mut state, -1.0, 1.0),
            lcg_f32(&mut state, -1.0, 1.0),
        ];
        if dot(dir, dir) < 0.01 {
            continue;
        }
        let orientation = lcg_f32(&mut state, -360.0, 360.0);
        let radius = lcg_f32(&mut state, 1.0, 64.0);
        let frame = ImpactFrame::new(origin, dir, orientation, radius).unwrap();
        // Oracle axis.
        let axis0 = normalize(dir);
        let perp = oracle_perpendicular(axis0);
        let axis2 = oracle_rotate(axis0, perp, orientation);
        let axis1 = cross(axis0, axis2);
        for (got, want) in frame.axis.iter().zip([axis0, axis1, axis2]) {
            for i in 0..3 {
                assert!((got[i] - want[i]).abs() <= 1e-5, "axis {got:?} vs {want:?}");
            }
        }
        // Corners, stock originalPoints.
        let corners = frame.corners();
        for (index, (s1, s2)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter()
            .enumerate()
        {
            for i in 0..3 {
                let want = origin[i] + s1 * radius * axis1[i] + s2 * radius * axis2[i];
                assert!((corners[index][i] - want).abs() <= 1e-4);
            }
        }
        // Projection uses dir unnormalized.
        assert_eq!(
            frame.projection(20.0),
            [dir[0] * -20.0, dir[1] * -20.0, dir[2] * -20.0]
        );
        // Vertex st.
        let point = corners[2];
        let vertex = frame.vertex(point, [9, 8, 7, 6]);
        let delta = [
            point[0] - origin[0],
            point[1] - origin[1],
            point[2] - origin[2],
        ];
        let scale = 0.5 * 1.0 / radius;
        let want_st = [
            0.5 + dot(delta, axis1) * scale,
            0.5 + dot(delta, axis2) * scale,
        ];
        assert!((vertex.st[0] - want_st[0]).abs() <= 1e-5);
        assert!((vertex.st[1] - want_st[1]).abs() <= 1e-5);
        assert_eq!(vertex.modulate, [9, 8, 7, 6]);
        assert_eq!(vertex.xyz, point);
    }
}

#[test]
fn impact_frame_refuses_bad_input() {
    assert!(ImpactFrame::new([0.0; 3], [0.0, 0.0, 1.0], 0.0, 0.0).is_none());
    assert!(ImpactFrame::new([0.0; 3], [0.0, 0.0, 1.0], 0.0, -5.0).is_none());
    assert!(ImpactFrame::new([0.0; 3], [0.0, 0.0, 1.0], 0.0, f32::NAN).is_none());
    assert!(ImpactFrame::new([0.0; 3], [0.0; 3], 0.0, 10.0).is_none());
    assert!(ImpactFrame::new([0.0; 3], [f32::NAN, 0.0, 0.0], 0.0, 10.0).is_none());
}

#[test]
fn color_bytes_match_stock() {
    let mut state = 0xc0109_u64;
    for _ in 0..10_000 {
        let color = [
            lcg_f32(&mut state, 0.0, 1.0),
            lcg_f32(&mut state, 0.0, 1.0),
            lcg_f32(&mut state, 0.0, 1.0),
            lcg_f32(&mut state, 0.0, 1.0),
        ];
        let want = [
            (color[0] * 255.0) as u8,
            (color[1] * 255.0) as u8,
            (color[2] * 255.0) as u8,
            (color[3] * 255.0) as u8,
        ];
        assert_eq!(color_bytes(color), want);
    }
    assert_eq!(color_bytes([2.0, -1.0, f32::NAN, 1.0]), [255, 0, 0, 255]);
}
