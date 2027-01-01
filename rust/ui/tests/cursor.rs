//! The virtual pointer cursor.
//!
//! Oracle: `oracle_mouse_event` transcribes the motion and clamp of
//! `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c` (integer cursor,
//! truncated bias), used where the two agree (4:3); #132 records the
//! wide-display case where stock builds disagree, which is why the
//! crate clamps to `visible()` instead.

mod common;

use common::RecordingDraw;
use ui::{Anchor, CanvasLayout, PointerCursor, PointerEvent, Rect};

fn layout(w: i32, h: i32, anchor: Anchor) -> CanvasLayout {
    CanvasLayout::new(&RecordingDraw::new(w, h).display, [640.0, 480.0], anchor)
}

/// UI_MouseEvent motion/clamp: cursor += d, clamped to
/// [-bias, 640+bias] x [0, 480], bias = (int)(uis.bias / uis.xscale).
#[allow(clippy::manual_clamp)] // transcribed stock clamp
fn oracle_mouse_event(pos: [i32; 2], d: [i32; 2], bias: i32) -> [i32; 2] {
    let mut x = pos[0] + d[0];
    if x < -bias {
        x = -bias;
    } else if x > 640 + bias {
        x = 640 + bias;
    }
    let mut y = pos[1] + d[1];
    if y < 0 {
        y = 0;
    } else if y > 480 {
        y = 480;
    }
    [x, y]
}

#[test]
fn motion_matches_mouse_event_at_4_3() {
    let layout = layout(800, 600, Anchor::Center);
    assert_eq!(layout.bias, [0.0, 0.0]);
    let mut cursor = PointerCursor {
        pos: [320.0, 240.0],
    };
    let mut oracle = [320i32, 240];
    let mut state = 0x5eed_u64;
    for _ in 0..2000 {
        let dx = (common::lcg(&mut state) % 401) as i32 - 200;
        let dy = (common::lcg(&mut state) % 401) as i32 - 200;
        cursor.apply(PointerEvent { dx, dy }, &layout, 1.0);
        oracle = oracle_mouse_event(oracle, [dx, dy], 0);
        // x matches the integer oracle exactly; y matches to the
        // f32 rounding of 600 / (600 * (1/480)) = 479.99997, where
        // stock's integer clamp says 480.
        assert_eq!(cursor.pos[0], oracle[0] as f32);
        assert!(
            (cursor.pos[1] - oracle[1] as f32).abs() <= 0.001,
            "{:?} vs {oracle:?}",
            cursor.pos
        );
    }
}

#[test]
fn clamp_is_the_visible_rect() {
    for (w, h) in [(1600, 900), (1280, 720)] {
        for anchor in [Anchor::Left, Anchor::Center, Anchor::Right, Anchor::Stretch] {
            let layout = layout(w, h, anchor);
            let v = layout.visible();
            let mut cursor = PointerCursor {
                pos: [320.0, 240.0],
            };
            cursor.apply(
                PointerEvent {
                    dx: -100000,
                    dy: -100000,
                },
                &layout,
                1.0,
            );
            assert_eq!(cursor.pos, [v.x, v.y], "{w}x{h} {anchor:?} min");
            cursor.apply(
                PointerEvent {
                    dx: 200000,
                    dy: 200000,
                },
                &layout,
                1.0,
            );
            assert_eq!(cursor.pos, [v.x + v.w, v.y + v.h], "{w}x{h} {anchor:?} max");
        }
    }
}

#[test]
fn journey_viewports_reach_the_edges() {
    for (w, h) in [(1600, 900), (1280, 720)] {
        let layout = layout(w, h, Anchor::Center);
        let mut cursor = PointerCursor {
            pos: [320.0, 240.0],
        };
        cursor.apply(PointerEvent { dx: -100000, dy: 0 }, &layout, 1.0);
        let phys = layout.to_physical(Rect::new(cursor.pos[0], cursor.pos[1], 0.0, 0.0));
        assert!(phys.x.abs() <= 0.01, "{w}x{h} left physical {}", phys.x);
        cursor.apply(PointerEvent { dx: 200000, dy: 0 }, &layout, 1.0);
        let phys = layout.to_physical(Rect::new(cursor.pos[0], cursor.pos[1], 0.0, 0.0));
        assert!(
            (phys.x - w as f32).abs() <= 0.01,
            "{w}x{h} right physical {}",
            phys.x
        );
    }
}

#[test]
fn units_per_count_scales() {
    let layout = layout(800, 600, Anchor::Center);
    let mut cursor = PointerCursor {
        pos: [100.0, 100.0],
    };
    cursor.apply(PointerEvent { dx: 10, dy: -4 }, &layout, 0.5);
    assert_eq!(cursor.pos, [105.0, 98.0]);
    cursor.apply(PointerEvent { dx: 10, dy: -4 }, &layout, 2.0);
    assert_eq!(cursor.pos, [125.0, 90.0]);
    cursor.apply(PointerEvent { dx: -100000, dy: 0 }, &layout, 0.5);
    assert_eq!(cursor.pos[0], layout.visible().x);
}

#[test]
fn non_finite_motion_is_ignored() {
    let layout = layout(800, 600, Anchor::Center);
    for units in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut cursor = PointerCursor {
            pos: [100.0, 100.0],
        };
        cursor.apply(PointerEvent { dx: 10, dy: 10 }, &layout, units);
        assert_eq!(cursor.pos, [100.0, 100.0], "{units}");
    }
}

#[test]
fn set_physical_inverts_the_layout() {
    for (w, h) in [(1600, 900), (1280, 720), (800, 600)] {
        let layout = layout(w, h, Anchor::Center);
        let v = layout.visible();
        let mut cursor = PointerCursor::default();
        cursor.set_physical([0.0, 0.0], &layout);
        assert_eq!(cursor.pos, [v.x, v.y]);
        cursor.set_physical([w as f32, h as f32], &layout);
        assert_eq!(cursor.pos, [v.x + v.w, v.y + v.h]);
        cursor.set_physical([w as f32 / 2.0, h as f32 / 2.0], &layout);
        assert!((cursor.pos[0] - 320.0).abs() <= 0.01);
        assert!((cursor.pos[1] - 240.0).abs() <= 0.01);
        // Past the display clamps to the edge.
        cursor.set_physical([-50.0, h as f32 + 50.0], &layout);
        assert_eq!(cursor.pos, [v.x, v.y + v.h]);
    }
}

#[test]
fn clamp_after_display_change() {
    let wide = layout(1600, 900, Anchor::Center);
    let mut cursor = PointerCursor {
        pos: [320.0, 240.0],
    };
    cursor.apply(PointerEvent { dx: -100000, dy: 0 }, &wide, 1.0);
    assert!(cursor.pos[0] < 0.0, "wide edge is in the pillar");
    let narrow = layout(800, 600, Anchor::Center);
    cursor.clamp(&narrow);
    assert_eq!(cursor.pos[0], 0.0);
    cursor.pos = [700.0, 500.0];
    cursor.clamp(&narrow);
    assert_eq!(cursor.pos[0], 640.0);
    assert!((cursor.pos[1] - 480.0).abs() <= 0.001);
}
