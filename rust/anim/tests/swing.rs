//! Layer 1 swing damping: each kept stock behavior from the
//! `anim::swing` docs, plus a test-local reference model swept against
//! the crate.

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

/// Reference model from the documented stock behavior.
fn reference_step(state: &mut SwingAngle, dest: f32, dt: i32, p: &SwingParams) -> f32 {
    if dt > 0 {
        let swing = angle_subtract(state.angle_deg, dest);
        if !state.swinging && swing.abs() > p.swing_tolerance_deg {
            state.swinging = true;
        }
        if state.swinging {
            let scale = if swing.abs() < p.swing_tolerance_deg * 0.5 {
                0.5
            } else if swing.abs() < p.swing_tolerance_deg {
                1.0
            } else {
                2.0
            };
            let step = dt as f32 * scale * p.speed_deg_per_ms;
            if step.abs() >= swing.abs() {
                state.angle_deg = angle_mod(dest);
                state.swinging = false;
            } else if swing > 0.0 {
                state.angle_deg = angle_mod(state.angle_deg - step);
            } else {
                state.angle_deg = angle_mod(state.angle_deg + step);
            }
        }
    }
    let lag = angle_subtract(dest, state.angle_deg);
    if lag > p.clamp_tolerance_deg {
        state.angle_deg = angle_mod(dest - (p.clamp_tolerance_deg - 1.0));
    } else if lag < -p.clamp_tolerance_deg {
        state.angle_deg = angle_mod(dest + (p.clamp_tolerance_deg - 1.0));
    }
    state.angle_deg
}

#[test]
fn agrees_with_reference_model_over_sweep() {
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
        let mut b = SwingAngle::default();
        let mut dest = 0.0f32;
        for step in 0..5000 {
            if next() % 20 == 0 {
                dest = (next() % 72000) as f32 / 100.0 - 360.0;
            }
            let dt = (next() % 40) as i32 - 2;
            let x = step_swing_angle(&mut a, dest, dt, &p);
            let y = reference_step(&mut b, dest, dt, &p);
            assert_eq!(x.to_bits(), y.to_bits(), "step {step}");
            assert_eq!(a, b, "step {step}");
        }
    }
}
