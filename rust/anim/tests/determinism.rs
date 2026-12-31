//! Determinism proof, the leaf's shape: FNV-1a digests of output bits
//! over fixed input tables, constants recorded at fill, plus
//! server/client agreement from independently loaded copies.
//!
//! The digests pin native bits. The fill also runs this file once on a
//! wasm runtime (wasm32-wasip1 under wasmtime, if the target can be
//! installed here) and records whether the constants match there; if
//! it cannot, the evidence says so rather than claiming cross-target
//! agreement.
//!
//! The Layer 1 digests run; the skeletal cases are 4b fill points.

mod common;

use anim::{
    ClipDesc, ClipId, LerpFrame, SwingAngle, SwingParams, step_lerp_frame, step_swing_angle,
};

struct Digest(u64);
impl Digest {
    fn new() -> Self {
        Digest(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn i32(&mut self, v: i32) {
        self.bytes(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
    fn bool(&mut self, v: bool) {
        self.bytes(&[v as u8]);
    }
}

fn timeline_digest() -> u64 {
    let mut flip = ClipDesc::from_fps(40, 6, 12, 30);
    flip.flipflop = true;
    let clips = [
        ClipDesc::from_fps(0, 10, 10, 15),
        ClipDesc::from_fps(20, -9, 4, 20),
        flip,
        ClipDesc::from_fps(100, 30, 0, 24),
    ];
    let mut d = Digest::new();
    for speed in [1.0f32, 1.5, 0.5] {
        let mut lf = LerpFrame::default();
        let mut t = 0i32;
        for step in 0..2000 {
            t += [16, 7, 33, 16, 50][step % 5];
            let id = ClipId((step / 250 % 4) as u16);
            let toggle = step % 500 == 499;
            step_lerp_frame(&mut lf, &clips, id, toggle, t, speed).unwrap();
            d.i32(lf.frame);
            d.i32(lf.old_frame);
            d.i32(lf.frame_time_ms);
            d.i32(lf.old_frame_time_ms);
            d.i32(lf.anim_start_ms);
            d.f32(lf.back_lerp);
        }
    }
    d.0
}

fn swing_digest() -> u64 {
    let mut d = Digest::new();
    for p in [
        SwingParams {
            swing_tolerance_deg: 25.0,
            clamp_tolerance_deg: 90.0,
            speed_deg_per_ms: 0.3,
        },
        SwingParams {
            swing_tolerance_deg: 15.0,
            clamp_tolerance_deg: 30.0,
            speed_deg_per_ms: 0.3,
        },
    ] {
        let mut s = SwingAngle::default();
        for step in 0..4000 {
            let dest = ((step * 37) % 720) as f32 - 360.0;
            let dt = [16, 8, 33, 16][step % 4];
            let out = step_swing_angle(&mut s, dest, dt, &p);
            d.f32(out);
            d.bool(s.swinging);
        }
    }
    d.0
}

#[test]
fn timeline_digest_pinned() {
    assert_eq!(timeline_digest(), 0x5e6d_2785_3f3c_0dfc, "recorded at fill");
}

#[test]
fn swing_digest_pinned() {
    assert_eq!(swing_digest(), 0xe18a_20c8_caba_7629, "recorded at fill");
}

#[test]
#[ignore = "fill: digest of pose locals and model transforms for each fixture rig over a layer and time table; constant recorded at fill"]
fn pose_digest_pinned() {}

#[test]
#[ignore = "fill: digest of palettes, sockets and hit boxes over the same table; constant recorded at fill"]
fn outputs_digest_pinned() {}

#[test]
#[ignore = "fill: server and client load the same blobs separately, evaluate the same cursors at the same times, and get bitwise equal hit boxes, sockets and palettes"]
fn server_and_client_agree_bitwise() {}

#[test]
#[ignore = "fill: a cursor first seen mid-clip (late join) evaluates bitwise equal to one stepped from the start"]
fn late_join_matches_continuous_play() {}
