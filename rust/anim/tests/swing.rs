//! Layer 1 swing damping: each kept stock behavior from the
//! `anim::swing` docs, plus a line-for-line transcription of stock
//! `CG_SwingAngles` (engine/code/cgame/cg_players.c) swept against
//! the crate over the stock domain (positive frame time, clamp
//! tolerance above swing tolerance). The crate's additions outside
//! that domain (clamp still applies when not swinging or at
//! non-positive dt) have their own cases above.

use anim::{SwingAngle, SwingParams, step_swing_angle};
use deterministic_math::{angle_mod, angle_subtract};

/// Stock torso yaw numbers.
fn torso() -> SwingParams {
    SwingParams {
        swing_tolerance_deg: 25.0,
        clamp_tolerance_deg: 90.0,
        speed_deg_per_ms: 0.3,
    }
}

#[test]
fn within_tolerance_stays_put() {
    let mut s = SwingAngle {
        angle_deg: 100.0,
        swinging: false,
    };
    let out = step_swing_angle(&mut s, 120.0, 16, &torso());
    assert!(!s.swinging);
    assert_eq!(out, 100.0);
    // Exactly at tolerance does not start (must exceed).
    let out = step_swing_angle(&mut s, 125.0, 16, &torso());
    assert!(!s.swinging);
    assert_eq!(out, 100.0);
}

#[test]
fn beyond_tolerance_starts_swinging() {
    let mut s = SwingAngle {
        angle_deg: 100.0,
        swinging: false,
    };
    let out = step_swing_angle(&mut s, 130.0, 16, &torso());
    assert!(s.swinging, "starts the same step");
    assert!(out > 100.0 && out < 130.0, "{out}");
}

#[test]
fn speed_ramps_with_distance() {
    // dt 10ms at 0.3 deg/ms: base step 3 deg, scaled 0.5 / 1 / 2.
    // Already swinging, so the deadzone does not gate the move.
    for (dest, want_step) in [(110.0f32, 1.5f32), (120.0, 3.0), (140.0, 6.0)] {
        let mut s = SwingAngle {
            angle_deg: 100.0,
            swinging: true,
        };
        let out = step_swing_angle(&mut s, dest, 10, &torso());
        assert_eq!(out, angle_mod(100.0 + want_step), "dest {dest}");
    }
    // And downward.
    let mut s = SwingAngle {
        angle_deg: 100.0,
        swinging: true,
    };
    assert_eq!(
        step_swing_angle(&mut s, 60.0, 10, &torso()),
        angle_mod(94.0)
    );
}

#[test]
fn arrives_exactly_and_stops() {
    for dest in [101.0f32, 99.0] {
        let mut s = SwingAngle {
            angle_deg: 100.0,
            swinging: true,
        };
        let out = step_swing_angle(&mut s, dest, 1000, &torso());
        assert_eq!(out, angle_mod(dest), "lands exactly");
        assert!(!s.swinging);
    }
}

#[test]
fn clamp_tolerance_pulls_to_edge() {
    // Dest 120 away, clamp 90: pulled to dest - 89 the same step.
    let mut s = SwingAngle {
        angle_deg: 0.0,
        swinging: false,
    };
    let out = step_swing_angle(&mut s, 120.0, 16, &torso());
    assert_eq!(out, angle_mod(120.0 - 89.0));
    let mut s = SwingAngle {
        angle_deg: 0.0,
        swinging: false,
    };
    let out = step_swing_angle(&mut s, -120.0, 16, &torso());
    assert_eq!(out, angle_mod(-120.0 + 89.0));
}

#[test]
fn wraps_across_the_seam() {
    // Angle 350, dest 10: short way is +20 through 360.
    let mut s = SwingAngle {
        angle_deg: 350.0,
        swinging: true,
    };
    let out = step_swing_angle(&mut s, 10.0, 10, &torso());
    assert!(
        angle_subtract(out, 350.0) > 0.0,
        "moved up through the seam: {out}"
    );
    // Long chase across the seam arrives.
    let mut s = SwingAngle {
        angle_deg: 350.0,
        swinging: false,
    };
    for _ in 0..200 {
        step_swing_angle(&mut s, 40.0, 16, &torso());
    }
    assert_eq!(s.angle_deg, angle_mod(40.0));
    assert!(!s.swinging);
}

#[test]
fn results_are_quantized() {
    let mut state = 0x1122_3344_5566_7788u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    let mut s = SwingAngle::default();
    for _ in 0..5000 {
        let dest = (next() % 72000) as f32 / 100.0 - 360.0;
        let dt = (next() % 50) as i32;
        let out = step_swing_angle(&mut s, dest, dt, &torso());
        assert_eq!(
            angle_mod(out).to_bits(),
            out.to_bits(),
            "on the short circle"
        );
        assert!((0.0..360.0).contains(&out));
    }
}

#[test]
fn non_positive_dt_only_clamps() {
    let mut s = SwingAngle {
        angle_deg: 100.0,
        swinging: true,
    };
    assert_eq!(step_swing_angle(&mut s, 130.0, 0, &torso()), 100.0);
    assert_eq!(step_swing_angle(&mut s, 130.0, -16, &torso()), 100.0);
    // But the clamp still applies.
    let mut s = SwingAngle {
        angle_deg: 0.0,
        swinging: false,
    };
    assert_eq!(
        step_swing_angle(&mut s, 120.0, 0, &torso()),
        angle_mod(31.0)
    );
}

/// Line-for-line transcription of stock `CG_SwingAngles`
/// (engine/code/cgame/cg_players.c), with `cg.frametime` as `dt`.
/// `AngleSubtract`/`AngleMod` are the leaf's stock expressions.
fn stock_swing_angles(
    destination: f32,
    swing_tolerance: f32,
    clamp_tolerance: f32,
    speed: f32,
    angle: &mut f32,
    swinging: &mut bool,
    frametime: i32,
) {
    if !*swinging {
        let swing = angle_subtract(*angle, destination);
        if swing > swing_tolerance || swing < -swing_tolerance {
            *swinging = true;
        }
    }
    if !*swinging {
        return;
    }
    let mut swing = angle_subtract(destination, *angle);
    let mut scale = swing.abs();
    if scale < swing_tolerance * 0.5 {
        scale = 0.5;
    } else if scale < swing_tolerance {
        scale = 1.0;
    } else {
        scale = 2.0;
    }
    if swing >= 0.0 {
        let mut move_ = frametime as f32 * scale * speed;
        if move_ >= swing {
            move_ = swing;
            *swinging = false;
        }
        *angle = angle_mod(*angle + move_);
    } else {
        let mut move_ = frametime as f32 * scale * -speed;
        if move_ <= swing {
            move_ = swing;
            *swinging = false;
        }
        *angle = angle_mod(*angle + move_);
    }
    swing = angle_subtract(destination, *angle);
    if swing > clamp_tolerance {
        *angle = angle_mod(destination - (clamp_tolerance - 1.0));
    } else if swing < -clamp_tolerance {
        *angle = angle_mod(destination + (clamp_tolerance - 1.0));
    }
}

#[test]
fn agrees_with_stock_c_over_sweep() {
    let mut state = 0x99aa_bbcc_ddee_ff00u64;
    let mut next = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    for p in [
        torso(),
        SwingParams {
            swing_tolerance_deg: 40.0,
            clamp_tolerance_deg: 90.0,
            speed_deg_per_ms: 0.3,
        },
        SwingParams {
            swing_tolerance_deg: 15.0,
            clamp_tolerance_deg: 30.0,
            speed_deg_per_ms: 0.3,
        },
        SwingParams {
            swing_tolerance_deg: 5.0,
            clamp_tolerance_deg: 10.0,
            speed_deg_per_ms: 1.0,
        },
    ] {
        let mut a = SwingAngle::default();
        let (mut angle, mut swinging) = (0.0f32, false);
        let mut dest = 0.0f32;
        for step in 0..5000 {
            if next() % 20 == 0 {
                dest = (next() % 72000) as f32 / 100.0 - 360.0;
            }
            let dt = (next() % 40) as i32 + 1;
            let x = step_swing_angle(&mut a, dest, dt, &p);
            stock_swing_angles(
                dest,
                p.swing_tolerance_deg,
                p.clamp_tolerance_deg,
                p.speed_deg_per_ms,
                &mut angle,
                &mut swinging,
                dt,
            );
            assert_eq!(x.to_bits(), angle.to_bits(), "step {step}");
            assert_eq!(a.swinging, swinging, "step {step}");
        }
    }
}
