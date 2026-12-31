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
//! Layer 1 and skeletal digests both run; the skeletal digest
//! tables live in `common` so the wasm scratch check can include the
//! same code.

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
    // Re-recorded after the review fix: clip switches no longer move
    // the showing frame into the old slot (stock restart), so the
    // digest table's switches blend differently. Was
    // 0x5e6d_2785_3f3c_0dfc at fill.
    assert_eq!(
        timeline_digest(),
        0x9e11_a39c_ce63_5b56,
        "recorded at review fix"
    );
}

#[test]
fn swing_digest_pinned() {
    assert_eq!(swing_digest(), 0xe18a_20c8_caba_7629, "recorded at fill");
}

#[test]
fn pose_digest_pinned() {
    assert_eq!(
        common::pose_digest(),
        0x8d97a0730f76af4a,
        "recorded at fill"
    );
}

#[test]
fn outputs_digest_pinned() {
    assert_eq!(
        common::outputs_digest(),
        0x1cc1875b85a732d9,
        "recorded at fill"
    );
}

#[test]
fn server_and_client_agree_bitwise() {
    // Independently loaded copies of the same blobs (the server and
    // client each load from bytes) evaluate the same cursors at the
    // same times to bitwise equal outputs.
    let (server_rig, server_clips) = common::biped_world();
    let (client_rig, client_clips) = common::biped_world();
    assert_eq!(server_rig.fingerprint(), client_rig.fingerprint());
    let layers = common::digest_layers(&server_clips, &server_rig);
    let mut server_pose = anim::Pose::for_rig(&server_rig);
    let mut client_pose = anim::Pose::for_rig(&client_rig);
    let placement = anim::Placement {
        axis: deterministic_math::angles_to_axis([0.0, 75.0, 0.0]),
        scale: 1.25,
    };
    for layer_set in &layers {
        for time in common::DIGEST_TIMES {
            anim::evaluate_pose(
                &server_rig,
                &server_clips,
                layer_set,
                time,
                &mut server_pose,
            )
            .unwrap();
            anim::evaluate_pose(
                &client_rig,
                &client_clips,
                layer_set,
                time,
                &mut client_pose,
            )
            .unwrap();
            assert_eq!(server_pose.local(), client_pose.local());
            assert_eq!(server_pose.model(), client_pose.model());
            let (mut server_boxes, mut client_boxes) = (Vec::new(), Vec::new());
            anim::compute_hit_boxes(&server_rig, &server_pose, &placement, 3, &mut server_boxes)
                .unwrap();
            anim::compute_hit_boxes(&client_rig, &client_pose, &placement, 3, &mut client_boxes)
                .unwrap();
            assert_eq!(server_boxes, client_boxes);
            let (mut server_palette, mut client_palette) = (Vec::new(), Vec::new());
            anim::compute_palette(&server_rig, &server_pose, &mut server_palette).unwrap();
            anim::compute_palette(&client_rig, &client_pose, &mut client_palette).unwrap();
            assert_eq!(server_palette, client_palette);
            assert_eq!(
                anim::compute_socket(&server_rig, &server_pose, anim::SocketId(0)).unwrap(),
                anim::compute_socket(&client_rig, &client_pose, anim::SocketId(0)).unwrap()
            );
        }
    }
}

#[test]
fn late_join_matches_continuous_play() {
    // A cursor is pure game time: evaluating first at a late time
    // gives the same bits as stepping through every earlier frame.
    let (rig, clips) = common::biped_world();
    let layers = common::digest_layers(&clips, &rig);
    let mut stepped = anim::Pose::for_rig(&rig);
    let mut late = anim::Pose::for_rig(&rig);
    for layer_set in &layers {
        for time in (0..=2000).step_by(16) {
            anim::evaluate_pose(&rig, &clips, layer_set, time, &mut stepped).unwrap();
        }
        anim::evaluate_pose(&rig, &clips, layer_set, 2000, &mut late).unwrap();
        assert_eq!(stepped.local(), late.local());
        assert_eq!(stepped.model(), late.model());
    }
}
