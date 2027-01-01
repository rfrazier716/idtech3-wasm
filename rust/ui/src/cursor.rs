//! The virtual pointer cursor, moved by relative `PointerEvent`s.
//!
//! Stock `UI_MouseEvent` in `engine/code/q3_ui/ui_atoms.c` adds the raw
//! `dx`, `dy` to an integer cursor in 640x480 units (one host pointer
//! unit per virtual unit) and clamps it to `[-bias, 640 + bias]` by `[0,
//! 480]`, with `bias = (int)(uis.bias / uis.xscale)`. The bias is
//! truncated toward zero, and OpenArena's shipped `ui.qvm` clamps at the
//! raw pixel bias with no conversion at all (#132), so stock clamps
//! differ between builds and from the drawn screen edge.
//!
//! Here the clamp is [`CanvasLayout::visible`], the same rectangle the
//! canvas draws into and hit tests read, so the cursor reaches exactly
//! the display's edges under every anchor. Motion scales by a
//! game-chosen `units_per_count` (stock: 1.0).

use contracts::PointerEvent;

use crate::canvas::CanvasLayout;

/// A cursor position in virtual units. Game-owned; keep one per canvas
/// space the pointer moves in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerCursor {
    pub pos: [f32; 2],
}

impl PointerCursor {
    /// Moves by `event` scaled by `units_per_count`, then clamps into
    /// `layout.visible()`. A NaN or infinite result leaves the cursor
    /// where it was.
    pub fn apply(&mut self, event: PointerEvent, layout: &CanvasLayout, units_per_count: f32) {
        let next = [
            self.pos[0] + event.dx as f32 * units_per_count,
            self.pos[1] + event.dy as f32 * units_per_count,
        ];
        if next[0].is_finite() && next[1].is_finite() {
            self.pos = next;
            self.clamp(layout);
        }
    }

    /// Clamps into `layout.visible()` without moving (after a display
    /// or anchor change).
    pub fn clamp(&mut self, layout: &CanvasLayout) {
        let v = layout.visible();
        for (axis, pos) in self.pos.iter_mut().enumerate() {
            let (lo, size) = if axis == 0 { (v.x, v.w) } else { (v.y, v.h) };
            let hi = lo + size;
            if *pos < lo {
                *pos = lo;
            } else if *pos > hi {
                *pos = hi;
            }
        }
    }

    /// Places the cursor at a physical point (an absolute pointer
    /// position from the game's own source), through
    /// [`CanvasLayout::to_virtual`], clamped. A point at or past a
    /// display edge lands exactly on the matching
    /// [`CanvasLayout::visible`] edge, so the bottom edge is the exact
    /// virtual height rather than its f32 inverse rounding.
    pub fn set_physical(&mut self, physical: [f32; 2], layout: &CanvasLayout) {
        let mut next = layout.to_virtual(physical);
        if next[0].is_finite() && next[1].is_finite() {
            let v = layout.visible();
            for axis in 0..2 {
                let (lo, size) = if axis == 0 { (v.x, v.w) } else { (v.y, v.h) };
                if layout.display[axis] > 0.0 && physical[axis] <= 0.0 {
                    next[axis] = lo;
                } else if layout.display[axis] > 0.0 && physical[axis] >= layout.display[axis] {
                    next[axis] = lo + size;
                }
            }
            self.pos = next;
            self.clamp(layout);
        }
    }
}
