//! Formatted text: glyph sources, color escapes, shadows, alignment,
//! truncation and measurement.
//!
//! C is the spec for what is claimed stock here:
//!
//! - Escapes: `Q_IsColorString` in `engine/code/qcommon/q_shared.c`
//!   (`^` then a byte that is non-negative as a signed char and
//!   `isalnum`, so `^a` and `^Z` are escapes too) and `ColorIndex` in
//!   `q_shared.h` (`(c - '0') & 7`: `^a` is index 1, red). A `^` not
//!   followed by an escape byte, and a trailing `^`, are drawn.
//!   `g_color_table` in `engine/code/qcommon/q_math.c` is
//!   [`Palette::STOCK`]. An escape keeps the base color's alpha
//!   (`CG_DrawStringExt`, `UI_DrawString2`).
//! - Grid glyphs: `CG_DrawChar` in `engine/code/cgame/cg_drawtools.c`
//!   (`ch &= 255`; space draws nothing but advances; row `ch >> 4`,
//!   column `ch & 15`, cell `0.0625`).
//! - Shadows and truncation: `CG_DrawStringExt` (the whole shadow pass
//!   first at `+2, +2`, black with the base alpha, escapes skipped and
//!   not applied; then the text; `maxChars` counts drawn glyphs, not
//!   escapes; color reset to `None` at the end).
//! - Metric glyphs: `Text_Paint` and `Text_Width` in
//!   `engine/code/ui/ui_main.c` (pen `y` is the baseline; a glyph draws
//!   at `y - top * s`, `image_width * s` by `image_height * s`, and
//!   advances `x_skip * s`, where `s = scale * glyph_scale`). Only the
//!   glyph arithmetic is taken from there; nothing of `ui_shared.c`.
//!
//! Not kept, as quirks no player depends on: stock `UI_DrawString`
//! centers and right-aligns by `strlen`, escapes included, so colored
//! text sits off center; here alignment measures what is drawn.
//! `Text_Paint` interleaves each glyph's shadow with the glyph; here
//! the shadow is always one pass first, as `CG_DrawStringExt`. Stock
//! positions are whole virtual units (`int x, y`); here they are `f32`.

use contracts::{Draw2d, Font, ShaderHandle};

use crate::canvas::Canvas;

/// Eight escape colors, indexed by the stock `ColorIndex`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette(pub [[f32; 4]; 8]);

impl Palette {
    /// Stock `g_color_table`: black, red, green, yellow, blue, cyan,
    /// magenta, white, all opaque.
    pub const STOCK: Palette = Palette([
        [0.0, 0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 1.0],
        [1.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 1.0, 1.0, 1.0],
        [1.0, 0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0, 1.0],
    ]);
}

/// What to do with color escapes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Escapes {
    /// Parse and apply from the palette (stock `forceColor` false).
    Apply(Palette),
    /// Parse and skip, keeping the base color (stock `forceColor`
    /// true).
    Strip,
    /// No parsing: `^` and its follower are glyphs like any other.
    Literal,
}

/// One piece of escape-parsed text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// A byte to draw.
    Glyph(u8),
    /// An escape selecting palette index `0..8`.
    Color(u8),
}

/// Iterator over the [`Span`]s of a byte string; see [`color_spans`].
#[derive(Clone, Debug)]
pub struct ColorSpans<'a> {
    text: &'a [u8],
    at: usize,
    parse: bool,
}

/// Splits `text` into glyphs and escapes by the stock rule. A NUL byte
/// ends the text, as it ends a C string. With `parse` false every byte
/// before the NUL is a glyph.
pub fn color_spans(text: &[u8], parse: bool) -> ColorSpans<'_> {
    ColorSpans { text, at: 0, parse }
}

impl Iterator for ColorSpans<'_> {
    type Item = Span;

    fn next(&mut self) -> Option<Span> {
        let _ = (self.text, self.at, self.parse);
        todo!("fill: Q_IsColorString (signed-char and isalnum tests), ColorIndex (c - '0') & 7")
    }
}

/// Where one glyph draws, relative to the pen, at scale 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    pub shader: ShaderHandle,
    /// Top-left of the quad relative to the pen.
    pub offset: [f32; 2],
    pub size: [f32; 2],
    /// Texture coordinates s1, t1, s2, t2.
    pub st: [f32; 4],
    /// Pen advance after this glyph.
    pub advance: f32,
    /// False for glyphs that advance without drawing (space).
    pub visible: bool,
}

/// A glyph source: the game's font, whatever its atlas shape.
/// Implement it for a proportional table of your own (stock q3_ui's
/// `propMap` is game data, not this crate's).
pub trait Glyphs {
    /// The quad for byte `ch` at scale 1.
    fn glyph(&self, ch: u8) -> GlyphQuad;
}

/// A fixed-cell sprite-sheet charset: `cols` by `rows` cells, byte `n`
/// at row `n / cols`, column `n % cols`. The stock charset is 16 by 16
/// ([`GridFont::stock`]). Bytes past the last cell and space advance
/// without drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFont {
    pub shader: ShaderHandle,
    pub cols: u8,
    pub rows: u8,
    /// Cell size in virtual units at scale 1 (stock small 8x16, big
    /// 16x16, giant 32x48).
    pub cell: [f32; 2],
}

impl GridFont {
    /// The stock 16x16 charset (`gfx/2d/bigchars`) at `cell` size.
    pub const fn stock(shader: ShaderHandle, cell: [f32; 2]) -> Self {
        Self {
            shader,
            cols: 16,
            rows: 16,
            cell,
        }
    }
}

impl Glyphs for GridFont {
    fn glyph(&self, ch: u8) -> GlyphQuad {
        let _ = ch;
        todo!("fill: CG_DrawChar cell math; 16x16 gives the stock 0.0625 bits")
    }
}

/// A registered `contracts::Font` (stock `fontInfo_t`). The pen `y` is
/// the baseline, as stock `Text_Paint`.
#[derive(Clone, Copy, Debug)]
pub struct MetricFont<'a> {
    pub font: &'a Font,
}

impl Glyphs for MetricFont<'_> {
    fn glyph(&self, ch: u8) -> GlyphQuad {
        let _ = ch;
        todo!(
            "fill: Text_Paint glyph math with glyph_scale folded in; missing glyph -> invisible, zero advance"
        )
    }
}

/// A drop shadow drawn under the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// Virtual offset at scale 1 (multiplied by [`TextStyle::scale`]).
    pub offset: [f32; 2],
    /// Shadow color; its alpha is the text's base alpha.
    pub rgb: [f32; 3],
}

impl Shadow {
    /// `CG_DrawStringExt`: black, two units right and down.
    pub const STOCK: Shadow = Shadow {
        offset: [2.0, 2.0],
        rgb: [0.0, 0.0, 0.0],
    };
}

/// Horizontal alignment about the given `x`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Where the text stops.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Truncate {
    #[default]
    None,
    /// At most this many glyphs, spaces included; escapes do not count
    /// (stock `maxChars`). Zero is zero glyphs (stock's `<= 0` meaning
    /// "all" is [`Truncate::None`]).
    Chars(usize),
    /// Stop before the first glyph whose advance would pass this many
    /// virtual units.
    Width(f32),
}

/// How a string draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    /// Multiplies glyph sizes, offsets, advances and the shadow offset.
    pub scale: f32,
    /// Base color; escapes replace its rgb and keep its alpha.
    pub color: [f32; 4],
    pub escapes: Escapes,
    pub shadow: Option<Shadow>,
    pub align: Align,
    pub truncate: Truncate,
}

impl Default for TextStyle {
    /// Scale 1, opaque white, stock escapes, no shadow, left, whole.
    fn default() -> Self {
        Self {
            scale: 1.0,
            color: [1.0, 1.0, 1.0, 1.0],
            escapes: Escapes::Apply(Palette::STOCK),
            shadow: None,
            align: Align::Left,
            truncate: Truncate::None,
        }
    }
}

/// The virtual width `text` draws at under `style` (after escapes and
/// truncation; alignment does not change it). Stock `CG_DrawStrlen`
/// times the cell width is this for a grid font at scale 1.
pub fn measure_text(glyphs: &impl Glyphs, text: &[u8], style: &TextStyle) -> f32 {
    let _ = (glyphs, text, style);
    todo!("fill: sum advances of drawn spans under truncate")
}

impl Canvas<'_> {
    /// Draws `text` with its pen at virtual `pos` (aligned about `x`;
    /// top of the cell for grid fonts, baseline for metric fonts).
    /// Returns the drawn width, as [`measure_text`]. Call order: shadow
    /// pass (one color set, every visible glyph), text pass (base
    /// color, then a set at each applied escape), color reset.
    pub fn draw_text(
        &mut self,
        glyphs: &impl Glyphs,
        pos: [f32; 2],
        text: &[u8],
        style: &TextStyle,
    ) -> f32 {
        let (draw, layout): (&mut dyn Draw2d, _) = self.raw();
        let _ = (draw, layout, glyphs, pos, text, style);
        todo!("fill: measure, align, shadow pass, text pass, reset")
    }
}
