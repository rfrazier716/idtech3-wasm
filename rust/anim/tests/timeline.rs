//! Layer 1 frame runner: each kept stock behavior from the
//! `anim::timeline` docs, plus a line-for-line transcription of the
//! stock C runner (`CG_RunLerpFrame`, `CG_SetLerpFrameAnimation`,
//! `CG_ClearLerpFrame` in `engine/code/cgame/cg_players.c`) swept
//! against the crate. C is the spec; the oracle is the C.

use anim::{AnimError, ClipDesc, ClipId, LerpFrame, step_lerp_frame};
use contracts::SceneEntity;

fn clip(first: i32, num: i32, loop_frames: i32, lerp: i32) -> ClipDesc {
    ClipDesc {
        first_frame: first,
        num_frames: num,
        loop_frames,
        frame_lerp_ms: lerp,
        initial_lerp_ms: lerp,
        reversed: false,
        flipflop: false,
    }
}

#[test]
fn from_fps_stock_conversion() {
    let c = ClipDesc::from_fps(10, 20, 5, 15);
    assert_eq!((c.frame_lerp_ms, c.initial_lerp_ms), (66, 66));
    assert!(!c.reversed && c.num_frames == 20);
    assert_eq!(
        ClipDesc::from_fps(0, 4, 0, 0).frame_lerp_ms,
        1000,
        "fps 0 counts as 1"
    );
    let c = ClipDesc::from_fps(30, -12, 0, 20);
    assert!(c.reversed && c.num_frames == 12 && c.first_frame == 30);
}

#[test]
fn first_step_starts_clip_after_initial_lerp() {
    let clips = [clip(100, 10, 10, 50)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 1000, 1.0).unwrap();
    assert_eq!(lf.clip, Some(ClipId(0)));
    assert_eq!(lf.anim_start_ms, 1050, "frame_time + initial_lerp");
    assert_eq!(lf.frame_time_ms, 1050);
    assert_eq!(lf.frame, 100);
    assert_eq!(lf.old_frame, 0, "blends from whatever was showing");
    assert_eq!(lf.back_lerp, 1.0);
}

#[test]
fn toggle_restarts_same_clip() {
    let clips = [clip(0, 10, 10, 50), clip(50, 10, 10, 50)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 0, 1.0).unwrap();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 500, 1.0).unwrap();
    let start = lf.anim_start_ms;
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 600, 1.0).unwrap();
    assert_eq!(lf.anim_start_ms, start, "same clip same toggle: no restart");
    step_lerp_frame(&mut lf, &clips, ClipId(0), true, 700, 1.0).unwrap();
    assert_ne!(lf.anim_start_ms, start, "flipped toggle restarts");
}

#[test]
fn frames_advance_at_frame_lerp() {
    let clips = [clip(10, 100, 100, 100)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 0, 1.0).unwrap();
    assert_eq!(lf.frame, 10);
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 99, 1.0).unwrap();
    assert_eq!(lf.frame, 10, "no advance before frame_time");
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 100, 1.0).unwrap();
    assert_eq!((lf.frame, lf.old_frame), (11, 10), "old trails");
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 350, 1.0).unwrap();
    assert_eq!(lf.frame, 12, "one frame per step call");
    assert_eq!(lf.frame_time_ms, 350);
}

#[test]
fn speed_scale_scales_frame_index() {
    let clips = [clip(0, 100, 100, 100)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 0, 1.5).unwrap();
    for t in [100, 200, 300, 400] {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.5).unwrap();
    }
    // f counts 1,2,3,4; index trunc(f * 1.5), last 6.
    assert_eq!(lf.frame, 6);
    assert_eq!(lf.frame_time_ms, 500, "lerp duration unchanged by scale");
}

#[test]
fn looping_wraps_into_loop_frames() {
    let clips = [clip(0, 10, 4, 10)];
    let mut lf = LerpFrame::default();
    let mut frames = Vec::new();
    for t in (0..=300).step_by(10) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
        frames.push(lf.frame);
    }
    assert_eq!(&frames[frames.len() - 8..], [7, 8, 9, 6, 7, 8, 9, 6]);
}

#[test]
fn non_looping_holds_last_frame() {
    let clips = [clip(20, 5, 0, 10)];
    let mut lf = LerpFrame::default();
    for t in (0..=1000).step_by(10) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
    }
    assert_eq!(lf.frame, 24);
    assert_eq!(lf.frame_time_ms, 1000, "frame_time follows now at the hold");
}

#[test]
fn flipflop_forward_then_back() {
    let mut c = clip(0, 4, 8, 10);
    c.flipflop = true;
    let clips = [c];
    let mut lf = LerpFrame::default();
    let mut frames = Vec::new();
    for t in (0..=160).step_by(10) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
        frames.push(lf.frame);
    }
    assert!(
        frames.windows(8).any(|w| w == [0, 1, 2, 3, 3, 2, 1, 0]),
        "{frames:?}"
    );
}

#[test]
fn reversed_plays_last_to_first() {
    let mut c = clip(10, 5, 5, 10);
    c.reversed = true;
    let clips = [c];
    let mut lf = LerpFrame::default();
    let mut frames = Vec::new();
    for t in (0..=100).step_by(10) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
        frames.push(lf.frame);
    }
    assert!(
        frames.windows(5).any(|w| w == [14, 13, 12, 11, 10]),
        "{frames:?}"
    );
}

#[test]
fn frame_times_clamped_to_now() {
    let clips = [clip(0, 100, 100, 1000)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 0, 1.0).unwrap();
    assert_eq!(lf.frame_time_ms, 0, "more than 200 ahead: pulled to now");
    lf.old_frame_time_ms = 5000;
    lf.frame_time_ms = 6000;
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 100, 1.0).unwrap();
    assert_eq!((lf.old_frame_time_ms, lf.frame_time_ms), (100, 100));
}

#[test]
fn back_lerp_stock_formula() {
    let clips = [clip(0, 100, 100, 100)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 0, 1.0).unwrap();
    for t in (0..2000).step_by(7) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
        assert!(
            (0.0..=1.0).contains(&lf.back_lerp),
            "t={t} {}",
            lf.back_lerp
        );
        let want = if lf.frame_time_ms == lf.old_frame_time_ms {
            0.0
        } else {
            1.0 - (t - lf.old_frame_time_ms) as f32
                / (lf.frame_time_ms - lf.old_frame_time_ms) as f32
        };
        assert_eq!(lf.back_lerp.to_bits(), want.to_bits(), "t={t}");
    }
}

#[test]
fn zero_frame_lerp_holds() {
    let clips = [clip(7, 10, 10, 0)];
    let mut lf = LerpFrame::default();
    for t in [0, 100, 10_000] {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
        assert_eq!(lf.frame, 7, "never advances, no div by zero");
    }
}

#[test]
fn unknown_clip_is_error_and_state_unchanged() {
    let clips = [clip(0, 10, 10, 50)];
    let mut lf = LerpFrame::default();
    step_lerp_frame(&mut lf, &clips, ClipId(0), false, 100, 1.0).unwrap();
    let before = lf;
    assert_eq!(
        step_lerp_frame(&mut lf, &clips, ClipId(9), true, 200, 1.0).unwrap_err(),
        AnimError::UnknownClip(ClipId(9))
    );
    assert_eq!(lf, before);
    assert_eq!(lf.back_lerp.to_bits(), before.back_lerp.to_bits());
    assert_eq!(
        lf.reset(&clips, ClipId(3), false, 0).unwrap_err(),
        AnimError::UnknownClip(ClipId(3))
    );
    assert_eq!(lf, before);
}

#[test]
fn reset_snaps_to_first_frame() {
    let mut rev = clip(10, 5, 0, 50);
    rev.reversed = true;
    let clips = [clip(10, 5, 0, 50), rev];
    let mut lf = LerpFrame::default();
    lf.reset(&clips, ClipId(0), true, 1234).unwrap();
    assert_eq!((lf.frame, lf.old_frame), (10, 10));
    assert_eq!((lf.frame_time_ms, lf.old_frame_time_ms), (1234, 1234));
    assert_eq!(lf.back_lerp, 0.0);
    assert_eq!(lf.anim_start_ms, 1234 + 50, "start plus initial lerp");
    lf.reset(&clips, ClipId(1), false, 2000).unwrap();
    assert_eq!(
        (lf.frame, lf.old_frame),
        (10, 10),
        "stock clear shows first_frame even reversed"
    );
    assert_eq!(lf.anim_start_ms, 2000 + 50);
}

#[test]
fn apply_to_writes_only_frame_fields() {
    let mut entity = SceneEntity {
        kind: 3,
        render_fx: 5,
        origin: [1.0, 2.0, 3.0],
        frame: -1,
        old_frame: -2,
        back_lerp: 9.0,
        skin_num: 7,
        radius: 42.0,
        ..SceneEntity::default()
    };
    let mut want = entity;
    let lf = LerpFrame {
        frame: 11,
        old_frame: 10,
        back_lerp: 0.25,
        ..LerpFrame::default()
    };
    lf.apply_to(&mut entity);
    want.frame = 11;
    want.old_frame = 10;
    want.back_lerp = 0.25;
    assert_eq!(entity, want, "no other field touched");
}

/// Line-for-line transcription of the stock C frame runner
/// (`CG_SetLerpFrameAnimation`, `CG_RunLerpFrame`,
/// `CG_ClearLerpFrame`, engine/code/cgame/cg_players.c), with
/// `cg.time` and the animation table as parameters and
/// `cg_animSpeed` nonzero. Field names are the C names. The toggle
/// is the stock ANIM_TOGGLEBIT in `animation_number`.
#[derive(Clone, Copy, Default)]
struct StockLerpFrame {
    animation_number: i32,
    animation: Option<usize>,
    frame: i32,
    old_frame: i32,
    frame_time: i32,
    old_frame_time: i32,
    animation_time: i32,
    backlerp: f32,
}

const ANIM_TOGGLEBIT: i32 = 1 << 9;

fn stock_set_lerp_frame_animation(clips: &[ClipDesc], lf: &mut StockLerpFrame, new_animation: i32) {
    lf.animation_number = new_animation;
    let new_animation = new_animation & !ANIM_TOGGLEBIT;
    assert!(new_animation >= 0 && (new_animation as usize) < clips.len());
    let anim = &clips[new_animation as usize];
    lf.animation = Some(new_animation as usize);
    lf.animation_time = lf.frame_time + anim.initial_lerp_ms;
}

fn stock_run_lerp_frame(
    clips: &[ClipDesc],
    lf: &mut StockLerpFrame,
    new_animation: i32,
    speed_scale: f32,
    cg_time: i32,
) {
    // see if the animation sequence is switching
    if new_animation != lf.animation_number || lf.animation.is_none() {
        stock_set_lerp_frame_animation(clips, lf, new_animation);
    }
    // if we have passed the current frame, move it to oldFrame and
    // calculate a new frame
    if cg_time >= lf.frame_time {
        lf.old_frame = lf.frame;
        lf.old_frame_time = lf.frame_time;
        let anim = &clips[lf.animation.unwrap()];
        assert!(anim.frame_lerp_ms != 0, "stock divides by frameLerp");
        if cg_time < lf.animation_time {
            lf.frame_time = lf.animation_time; // initial lerp
        } else {
            lf.frame_time = lf.old_frame_time + anim.frame_lerp_ms;
        }
        let mut f = (lf.frame_time - lf.animation_time) / anim.frame_lerp_ms;
        f = (f as f32 * speed_scale) as i32; // adjust for haste, etc
        let mut num_frames = anim.num_frames;
        if anim.flipflop {
            num_frames *= 2;
        }
        if f >= num_frames {
            f -= num_frames;
            if anim.loop_frames != 0 {
                f %= anim.loop_frames;
                f += anim.num_frames - anim.loop_frames;
            } else {
                f = num_frames - 1;
                lf.frame_time = cg_time;
            }
        }
        if anim.reversed {
            lf.frame = anim.first_frame + anim.num_frames - 1 - f;
        } else if anim.flipflop && f >= anim.num_frames {
            lf.frame = anim.first_frame + anim.num_frames - 1 - (f % anim.num_frames);
        } else {
            lf.frame = anim.first_frame + f;
        }
        if cg_time > lf.frame_time {
            lf.frame_time = cg_time;
        }
    }
    if lf.frame_time > cg_time + 200 {
        lf.frame_time = cg_time;
    }
    if lf.old_frame_time > cg_time {
        lf.old_frame_time = cg_time;
    }
    lf.backlerp = if lf.frame_time == lf.old_frame_time {
        0.0
    } else {
        1.0 - (cg_time - lf.old_frame_time) as f32 / (lf.frame_time - lf.old_frame_time) as f32
    };
}

fn stock_clear_lerp_frame(
    clips: &[ClipDesc],
    lf: &mut StockLerpFrame,
    animation_number: i32,
    cg_time: i32,
) {
    lf.frame_time = cg_time;
    lf.old_frame_time = cg_time;
    stock_set_lerp_frame_animation(clips, lf, animation_number);
    lf.old_frame = clips[lf.animation.unwrap()].first_frame;
    lf.frame = lf.old_frame;
}

fn assert_matches_stock(lf: &LerpFrame, stock: &StockLerpFrame, ctx: &str) {
    assert_eq!(lf.frame, stock.frame, "{ctx} frame");
    assert_eq!(lf.old_frame, stock.old_frame, "{ctx} old_frame");
    assert_eq!(lf.frame_time_ms, stock.frame_time, "{ctx} frame_time");
    assert_eq!(
        lf.old_frame_time_ms, stock.old_frame_time,
        "{ctx} old_frame_time"
    );
    assert_eq!(lf.anim_start_ms, stock.animation_time, "{ctx} anim_start");
    assert_eq!(
        lf.back_lerp.to_bits(),
        stock.backlerp.to_bits(),
        "{ctx} backlerp"
    );
}

#[test]
fn agrees_with_stock_c_over_sweep() {
    let mut flip = clip(40, 6, 12, 33);
    flip.flipflop = true;
    let mut flip_hold = clip(60, 4, 0, 25);
    flip_hold.flipflop = true;
    let mut rev = clip(80, 9, 4, 47);
    rev.reversed = true;
    let clips = [
        clip(0, 10, 10, 50),
        clip(20, 5, 0, 16),
        flip,
        rev,
        clip(100, 30, 7, 100),
        flip_hold,
    ];
    let mut state = 0xabcdef01_23456789u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    for speed in [1.0f32, 1.5, 0.5, 2.0] {
        let mut lf = LerpFrame::default();
        let mut stock = StockLerpFrame::default();
        // Stock state always carries a frame time; prime both with a
        // clear at 0 so the crate's Default seed addition (its own
        // case above) is not in play.
        lf.reset(&clips, ClipId(0), false, 0).unwrap();
        stock_clear_lerp_frame(&clips, &mut stock, 0, 0);
        stock.backlerp = lf.back_lerp;
        let mut t = 0i32;
        for step in 0..6000 {
            // Small increments: switches land mid-frame-interval.
            t += (next() % 37) as i32;
            let id = ClipId((next() % 6) as u16);
            let toggle = next() % 7 == 0;
            let number = id.0 as i32 | if toggle { ANIM_TOGGLEBIT } else { 0 };
            if next() % 211 == 0 {
                lf.reset(&clips, id, toggle, t).unwrap();
                stock_clear_lerp_frame(&clips, &mut stock, number, t);
                // Stock clear leaves backlerp stale; the crate zeroes
                // it. Compare after the next run step instead.
                stock.backlerp = lf.back_lerp;
            } else {
                step_lerp_frame(&mut lf, &clips, id, toggle, t, speed).unwrap();
                stock_run_lerp_frame(&clips, &mut stock, number, speed, t);
            }
            assert_matches_stock(&lf, &stock, &format!("speed {speed} step {step} t {t}"));
        }
    }
}

#[test]
fn clip_switch_blends_without_jump_or_freeze() {
    // Two 10 fps clips; switch mid-interval. Stock keeps blending
    // from the showing frame into the new clip's first frame.
    let clips = [clip(0, 100, 100, 100), clip(200, 100, 100, 100)];
    let mut lf = LerpFrame::default();
    let mut stock = StockLerpFrame::default();
    for t in (0..=1000).step_by(10) {
        let id = if t < 560 { ClipId(0) } else { ClipId(1) };
        step_lerp_frame(&mut lf, &clips, id, false, t, 1.0).unwrap();
        stock_run_lerp_frame(&clips, &mut stock, id.0 as i32, 1.0, t);
        assert_matches_stock(&lf, &stock, &format!("t {t}"));
    }
}

#[test]
fn non_looping_flipflop_holds_first_frame() {
    let mut c = clip(10, 4, 0, 10);
    c.flipflop = true;
    let clips = [c];
    let mut lf = LerpFrame::default();
    for t in (0..=1000).step_by(10) {
        step_lerp_frame(&mut lf, &clips, ClipId(0), false, t, 1.0).unwrap();
    }
    assert_eq!(lf.frame, 10, "return pass ends at first_frame, as stock");
}

#[test]
fn extreme_inputs_do_not_panic() {
    // Review probes: reversed clip with a huge negative speed scale,
    // flip-flop clip with 2^30 frames. Debug builds panicked on
    // subtraction overflow before the fix.
    let mut rev = clip(0, 10, 0, 10);
    rev.reversed = true;
    let mut flip = clip(0, 1 << 30, 0, 10);
    flip.flipflop = true;
    let clips = [rev, flip, clip(i32::MAX - 5, i32::MAX, i32::MAX, 1)];
    for (id, speed) in [
        (ClipId(0), -1e10f32),
        (ClipId(0), f32::INFINITY),
        (ClipId(0), f32::NAN),
        (ClipId(1), 1.0),
        (ClipId(1), -1e10),
        (ClipId(2), 1e10),
    ] {
        let mut lf = LerpFrame::default();
        for t in [0, 10, 100, 100_000] {
            step_lerp_frame(&mut lf, &clips, id, false, t, speed).unwrap();
        }
    }
}
