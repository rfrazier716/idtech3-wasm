//! The virtual canvas: layout math, and drawing through `Draw2d`.
//!
//! C is the spec for the two stock layouts this generalizes, both run
//! as QVM code (all f32: q3lcc's `double` is 4 bytes):
//!
//! - `CG_AdjustFrom640` in `engine/code/cgame/cg_drawtools.c`: scale
//!   each axis independently, no bias (its widescreen branch is
//!   `#if 0`). That is [`Anchor::Stretch`].
//! - `UI_Init` and `UI_AdjustFrom640` in `engine/code/q3_ui/ui_atoms.c`:
//!   `xscale = vidWidth * (1.0/640.0)`, `yscale = vidHeight *
//!   (1.0/480.0)`; when `vidWidth * 480 > vidHeight * 640` (wider than
//!   4:3) `bias = 0.5 * (vidWidth - vidHeight * (640.0/480.0))` and
//!   `xscale = yscale`, else bias 0 and the axes stretch. Physical
//!   `x = x * xscale + bias`, `y = y * yscale`. That is
//!   [`Anchor::Center`].
//!
//! [`Anchor::Left`] and [`Anchor::Right`] are the same uniform scale
//! with the bias at 0 or doubled, so a HUD can pin elements to either
//! edge of a wide display in the same frame (`Canvas::set_anchor`).
//! On a display no wider than the virtual aspect, every anchor but
//! `Stretch` falls back to the stock q3_ui rule (stretch both axes,
//! bias 0); no anchor letterboxes vertically.
//!
//! The virtual aspect generalizes 640x480: the width test is `w * vh >
//! h * vw` and the factors are `w * (1.0 / vw)`, `h * (1.0 / vh)` and
//! `vw / vh`, which are the stock expressions bit for bit at 640x480.
//!
//! Degenerate inputs (a display or virtual size that is zero, negative
//! or not finite, or so small its reciprocal or the resulting scale is
//! not finite) give a layout with zero scale: everything draws at
//! zero size and [`CanvasLayout::to_virtual`] answers the virtual
//! origin. Nothing produces NaN from a bad display.

use contracts::{DisplayConfig, Draw2d, ShaderHandle};

/// Where the virtual space sits on a display wider than it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Anchor {
    /// Uniform scale, pinned to the left edge.
    Left,
    /// Uniform scale, centered (stock q3_ui).
    #[default]
    Center,
    /// Uniform scale, pinned to the right edge.
    Right,
    /// Each axis scaled to fill (stock cgame).
    Stretch,
}

/// An axis-aligned rectangle, top-left origin, `y` down.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Whether `p` is inside, edges included (stock item bounds test in
    /// `UI_MouseEvent`, `engine/code/q3_ui/ui_atoms.c`: `x < left || x >
    /// right` is outside).
    pub fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] <= self.x + self.w && p[1] >= self.y && p[1] <= self.y + self.h
    }
}

/// The mapping between one virtual space and the display, for one
/// anchor. Plain data: recompute it when the display or anchor changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CanvasLayout {
    /// Virtual size the layout was built for.
    pub virtual_size: [f32; 2],
    /// Physical units per virtual unit, per axis.
    pub scale: [f32; 2],
    /// Physical offset of the virtual origin.
    pub bias: [f32; 2],
    /// Physical display size the layout was built for.
    pub display: [f32; 2],
}

impl CanvasLayout {
    /// The layout of `virtual_size` on `display` under `anchor`.
    pub fn new(display: &DisplayConfig, virtual_size: [f32; 2], anchor: Anchor) -> Self {
        let dw = display.width as f32;
        let dh = display.height as f32;
        let (vw, vh) = (virtual_size[0], virtual_size[1]);
        // A positive but subnormal virtual size has an infinite
        // reciprocal, which would make the scale infinite and the
        // drawn coordinates NaN; that is degenerate too.
        let valid = dw > 0.0
            && dh > 0.0
            && vw > 0.0
            && vh > 0.0
            && vw.is_finite()
            && vh.is_finite()
            && (1.0 / vw).is_finite()
            && (1.0 / vh).is_finite();
        if !valid {
            return Self {
                virtual_size,
                scale: [0.0, 0.0],
                bias: [0.0, 0.0],
                display: [dw, dh],
            };
        }
        // Stretch is cgame's CG_AdjustFrom640: screenXScale is
        // vidWidth / 640.0 (a division). The other anchors are q3_ui's
        // UI_Init: vidWidth * (1.0/640.0) (a multiplication). The two
        // differ in the last bit for some widths, so each keeps its
        // stock expression, generalized to the virtual size.
        let (scale, bias_x) = match anchor {
            Anchor::Stretch => ([dw / vw, dh / vh], 0.0),
            Anchor::Left | Anchor::Center | Anchor::Right => {
                let xscale = dw * (1.0 / vw);
                let yscale = dh * (1.0 / vh);
                if dw * vh > dh * vw {
                    let center_bias = 0.5 * (dw - dh * (vw / vh));
                    let bias = match anchor {
                        Anchor::Left => 0.0,
                        Anchor::Center => center_bias,
                        _ => center_bias * 2.0,
                    };
                    ([yscale, yscale], bias)
                } else {
                    ([xscale, yscale], 0.0)
                }
            }
        };
        if !scale[0].is_finite() || !scale[1].is_finite() || !bias_x.is_finite() {
            return Self {
                virtual_size,
                scale: [0.0, 0.0],
                bias: [0.0, 0.0],
                display: [dw, dh],
            };
        }
        Self {
            virtual_size,
            scale,
            bias: [bias_x, 0.0],
            display: [dw, dh],
        }
    }

    /// A virtual rectangle in physical units.
    pub fn to_physical(&self, rect: Rect) -> Rect {
        Rect {
            x: rect.x * self.scale[0] + self.bias[0],
            y: rect.y * self.scale[1] + self.bias[1],
            w: rect.w * self.scale[0],
            h: rect.h * self.scale[1],
        }
    }

    /// A physical point in virtual units: the exact inverse of
    /// [`Self::to_physical`] up to rounding; the virtual origin when the
    /// scale is zero.
    pub fn to_virtual(&self, physical: [f32; 2]) -> [f32; 2] {
        let mut out = [0.0; 2];
        for axis in 0..2 {
            if self.scale[axis] != 0.0 {
                out[axis] = (physical[axis] - self.bias[axis]) / self.scale[axis];
            }
        }
        out
    }

    /// The virtual rectangle the whole display covers: wider than the
    /// virtual space when the bias is nonzero (negative `x` on the left
    /// pillar). The pointer clamp and the hit tests both use this.
    ///
    /// The y edge is exact: no anchor letterboxes vertically and the
    /// y bias is always 0, so the display covers `0..virtual height`
    /// exactly, not the f32 rounding of `h / (h * (1.0 / vh))` (which
    /// is 479.99997 at 800x600, where stock's integer clamp says 480).
    pub fn visible(&self) -> Rect {
        let tl = self.to_virtual([0.0, 0.0]);
        let br = self.to_virtual(self.display);
        let (y, h) = if self.scale[1] != 0.0 && self.bias[1] == 0.0 {
            (0.0, self.virtual_size[1])
        } else {
            (tl[1], br[1] - tl[1])
        };
        Rect {
            x: tl[0],
            y,
            w: br[0] - tl[0],
            h,
        }
    }
}

/// Which way a bar fills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BarFill {
    #[default]
    LeftToRight,
    RightToLeft,
    BottomToTop,
    TopToBottom,
}

/// One frame's drawing surface: the game's `Draw2d` plus a layout.
///
/// Every drawing method that takes a color sets it, draws, and resets
/// the color to `None` (opaque white), as stock `CG_FillRect` does, so
/// the calls a method makes are fixed by its inputs alone.
pub struct Canvas<'a> {
    draw: &'a mut dyn Draw2d,
    white: ShaderHandle,
    display: DisplayConfig,
    layout: CanvasLayout,
    anchor: Anchor,
}

impl<'a> Canvas<'a> {
    /// A canvas over `draw` for `virtual_size` under `anchor`. `white`
    /// is the game's registered solid-white shader (stock
    /// `cgs.media.whiteShader`), which rectangles and bars draw with.
    pub fn new(
        draw: &'a mut dyn Draw2d,
        virtual_size: [f32; 2],
        anchor: Anchor,
        white: ShaderHandle,
    ) -> Self {
        let display = draw.display();
        let layout = CanvasLayout::new(&display, virtual_size, anchor);
        Self {
            draw,
            white,
            display,
            layout,
            anchor,
        }
    }

    pub fn layout(&self) -> &CanvasLayout {
        &self.layout
    }

    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    /// Re-anchors for the draws that follow (HUD: left, center and
    /// right elements in one frame). Re-reads nothing from the host.
    pub fn set_anchor(&mut self, anchor: Anchor) {
        self.anchor = anchor;
        self.layout = CanvasLayout::new(&self.display, self.layout.virtual_size, anchor);
    }

    /// Passes a color through to `Draw2d::set_color`, for
    /// [`Self::draw_pic`] in a tint.
    pub fn set_color(&mut self, color: Option<[f32; 4]>) {
        self.draw.set_color(color);
    }

    /// A solid rectangle (stock `CG_FillRect`: texture coordinates all
    /// zero, white shader).
    pub fn fill_rect(&mut self, rect: Rect, color: [f32; 4]) {
        let p = self.layout.to_physical(rect);
        self.draw.set_color(Some(color));
        self.draw.draw_pic(p.x, p.y, p.w, p.h, [0.0; 4], self.white);
        self.draw.set_color(None);
    }

    /// An outline `thickness` virtual units wide, inside `rect` (stock
    /// `CG_DrawRect`: top and bottom full width with thickness scaled by
    /// the y scale, then the sides between them scaled by the x scale;
    /// four draws in that order).
    pub fn draw_border(&mut self, rect: Rect, thickness: f32, color: [f32; 4]) {
        // CG_DrawTopBottom then CG_DrawSides(x, y + size, w, h - size*2),
        // each adjusting from virtual and scaling size on its own axis.
        let p = self.layout.to_physical(rect);
        let size_y = thickness * self.layout.scale[1];
        let size_x = thickness * self.layout.scale[0];
        let side_y = (rect.y + thickness) * self.layout.scale[1] + self.layout.bias[1];
        let side_h = (rect.h - thickness * 2.0) * self.layout.scale[1];
        self.draw.set_color(Some(color));
        for q in [
            [p.x, p.y, p.w, size_y],
            [p.x, p.y + p.h - size_y, p.w, size_y],
            [p.x, side_y, size_x, side_h],
            [p.x + p.w - size_x, side_y, size_x, side_h],
        ] {
            self.draw
                .draw_pic(q[0], q[1], q[2], q[3], [0.0; 4], self.white);
        }
        self.draw.set_color(None);
    }

    /// `shader` over `rect` with full texture coordinates, in the
    /// current color (stock `CG_DrawPic`; sets no color).
    pub fn draw_pic(&mut self, rect: Rect, shader: ShaderHandle) {
        self.draw_pic_st(rect, [0.0, 0.0, 1.0, 1.0], shader);
    }

    /// `shader` over `rect` with texture coordinates `st` (s1, t1, s2,
    /// t2), in the current color.
    pub fn draw_pic_st(&mut self, rect: Rect, st: [f32; 4], shader: ShaderHandle) {
        let p = self.layout.to_physical(rect);
        self.draw.draw_pic(p.x, p.y, p.w, p.h, st, shader);
    }

    /// A progress or status bar: `back` over the whole of `rect` when
    /// given, then `fill` over the `fraction` of it in `direction`.
    /// `fraction` is clamped to `[0, 1]`; NaN draws an empty bar. A
    /// zero fraction draws no fill quad.
    pub fn draw_bar(
        &mut self,
        rect: Rect,
        fraction: f32,
        direction: BarFill,
        fill: [f32; 4],
        back: Option<[f32; 4]>,
    ) {
        if let Some(back) = back {
            self.fill_rect(rect, back);
        }
        // NaN fraction reads as an empty bar; clamp alone would keep
        // NaN, so the NaN arm stays separate from the range clamp.
        let fraction = if fraction.is_nan() {
            0.0
        } else {
            fraction.clamp(0.0, 1.0)
        };
        if fraction == 0.0 {
            return;
        }
        let mut r = rect;
        match direction {
            BarFill::LeftToRight => r.w = rect.w * fraction,
            BarFill::RightToLeft => {
                r.x = rect.x + rect.w * (1.0 - fraction);
                r.w = rect.w * fraction;
            }
            BarFill::BottomToTop => {
                r.y = rect.y + rect.h * (1.0 - fraction);
                r.h = rect.h * fraction;
            }
            BarFill::TopToBottom => r.h = rect.h * fraction,
        }
        self.fill_rect(r, fill);
    }

    /// The borrowed `Draw2d`, for the text drawing in [`crate::text`].
    pub(crate) fn raw(&mut self) -> (&mut dyn Draw2d, &CanvasLayout) {
        (&mut *self.draw, &self.layout)
    }
}
