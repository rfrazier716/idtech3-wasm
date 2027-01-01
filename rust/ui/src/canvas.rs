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
//! or not finite) give a layout with zero scale: everything draws at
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
        let _ = p;
        todo!("fill: inclusive bounds; NaN point is outside")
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
        let _ = (display, virtual_size, anchor);
        todo!(
            "fill: module docs; stock expressions bit for bit at 640x480; degenerate -> zero scale"
        )
    }

    /// A virtual rectangle in physical units.
    pub fn to_physical(&self, rect: Rect) -> Rect {
        let _ = rect;
        todo!("fill: x * sx + bx, y * sy + by, w * sx, h * sy")
    }

    /// A physical point in virtual units: the exact inverse of
    /// [`Self::to_physical`] up to rounding; the virtual origin when the
    /// scale is zero.
    pub fn to_virtual(&self, physical: [f32; 2]) -> [f32; 2] {
        let _ = physical;
        todo!("fill: (p - bias) / scale, zero scale -> origin")
    }

    /// The virtual rectangle the whole display covers: wider than the
    /// virtual space when the bias is nonzero (negative `x` on the left
    /// pillar). The pointer clamp and the hit tests both use this.
    pub fn visible(&self) -> Rect {
        let _ = self;
        todo!("fill: to_virtual of (0,0) and the display's far corner")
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
        let _ = (anchor, &self.display);
        todo!("fill: rebuild the layout from the stored display and virtual size")
    }

    /// Passes a color through to `Draw2d::set_color`, for
    /// [`Self::draw_pic`] in a tint.
    pub fn set_color(&mut self, color: Option<[f32; 4]>) {
        self.draw.set_color(color);
    }

    /// A solid rectangle (stock `CG_FillRect`: texture coordinates all
    /// zero, white shader).
    pub fn fill_rect(&mut self, rect: Rect, color: [f32; 4]) {
        let _ = (rect, color, self.white);
        todo!("fill: set, one draw_pic, reset")
    }

    /// An outline `thickness` virtual units wide, inside `rect` (stock
    /// `CG_DrawRect`: top and bottom full width with thickness scaled by
    /// the y scale, then the sides between them scaled by the x scale;
    /// four draws in that order).
    pub fn draw_border(&mut self, rect: Rect, thickness: f32, color: [f32; 4]) {
        let _ = (rect, thickness, color);
        todo!("fill: transcribe CG_DrawRect/CG_DrawTopBottom/CG_DrawSides")
    }

    /// `shader` over `rect` with full texture coordinates, in the
    /// current color (stock `CG_DrawPic`; sets no color).
    pub fn draw_pic(&mut self, rect: Rect, shader: ShaderHandle) {
        let _ = (rect, shader);
        todo!("fill: st (0,0,1,1)")
    }

    /// `shader` over `rect` with texture coordinates `st` (s1, t1, s2,
    /// t2), in the current color.
    pub fn draw_pic_st(&mut self, rect: Rect, st: [f32; 4], shader: ShaderHandle) {
        let _ = (rect, st, shader);
        todo!("fill: map rect, pass st through")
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
        let _ = (rect, fraction, direction, fill, back);
        todo!("fill: back then fill, each set/draw/reset")
    }

    /// The borrowed `Draw2d`, for the text drawing in [`crate::text`].
    pub(crate) fn raw(&mut self) -> (&mut dyn Draw2d, &CanvasLayout) {
        (&mut *self.draw, &self.layout)
    }
}
