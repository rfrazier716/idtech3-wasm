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
        let byte = *self.text.get(self.at)?;
        if byte == 0 {
            self.at = self.text.len();
            return None;
        }
        // Q_IsColorString: '^' then a byte that is non-negative as a
        // signed char and isalnum. ColorIndex(c) is (c - '0') & 7.
        if self.parse
            && byte == b'^'
            && let Some(&next) = self.text.get(self.at + 1)
            && next != 0
            && (next as i8) >= 0
            && next.is_ascii_alphanumeric()
        {
            self.at += 2;
            return Some(Span::Color((next.wrapping_sub(b'0')) & 7));
        }
        self.at += 1;
        Some(Span::Glyph(byte))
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
        let cols = self.cols as usize;
        let rows = self.rows as usize;
        let index = ch as usize;
        let visible = ch != b' ' && cols > 0 && rows > 0 && index < cols * rows;
        let st = if cols > 0 && rows > 0 {
            let col = (index % cols) as f32;
            let row = (index / cols) as f32;
            [
                col / cols as f32,
                row / rows as f32,
                (col + 1.0) / cols as f32,
                (row + 1.0) / rows as f32,
            ]
        } else {
            [0.0; 4]
        };
        GlyphQuad {
            shader: self.shader,
            offset: [0.0, 0.0],
            size: self.cell,
            st,
            advance: self.cell[0],
            visible,
        }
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
        // Text_Paint: yadj = useScale * top with useScale = scale *
        // glyphScale; the style scale multiplies later, so fold
        // glyph_scale in here. A byte past the table draws nothing.
        match self.font.glyphs.get(ch as usize) {
            Some(g) => {
                let s = self.font.glyph_scale;
                GlyphQuad {
                    shader: g.shader,
                    offset: [0.0, -(g.top as f32) * s],
                    size: [g.image_width as f32 * s, g.image_height as f32 * s],
                    st: [g.s, g.t, g.s2, g.t2],
                    advance: g.x_skip as f32 * s,
                    visible: true,
                }
            }
            None => GlyphQuad {
                shader: ShaderHandle(0),
                offset: [0.0, 0.0],
                size: [0.0, 0.0],
                st: [0.0; 4],
                advance: 0.0,
                visible: false,
            },
        }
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
    drawn_width(glyphs, text, style).0
}

/// How many glyphs draw, and their total advance, under truncation.
/// Escapes after the last drawn glyph are not applied, as stock's
/// `cnt < maxChars` loop never reaches them.
fn drawn_width(glyphs: &impl Glyphs, text: &[u8], style: &TextStyle) -> (f32, usize, bool) {
    let parse = !matches!(style.escapes, Escapes::Literal);
    let mut width = 0.0f32;
    let mut count = 0usize;
    for span in color_spans(text, parse) {
        if let Span::Glyph(ch) = span {
            let advance = glyphs.glyph(ch).advance * style.scale;
            let stop = match style.truncate {
                Truncate::None => false,
                Truncate::Chars(n) => count >= n,
                Truncate::Width(w) => width + advance > w,
            };
            if stop {
                return (width, count, true);
            }
            width += advance;
            count += 1;
        }
    }
    // The string ended exactly at the limit: stock's cnt < maxChars
    // loop stops before a trailing escape there, so it is a cut even
    // though no glyph triggered the stop. A trailing escape short of
    // the limit still applies, as stock's loop reaches it.
    let cut = match style.truncate {
        Truncate::None => false,
        Truncate::Chars(n) => count >= n,
        Truncate::Width(w) => width >= w,
    };
    (width, count, cut)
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
        let (width, count, cut) = drawn_width(glyphs, text, style);
        let start_x = match style.align {
            Align::Left => pos[0],
            Align::Center => pos[0] - width / 2.0,
            Align::Right => pos[0] - width,
        };
        let parse = !matches!(style.escapes, Escapes::Literal);
        let (draw, layout): (&mut dyn Draw2d, _) = self.raw();
        let layout = *layout;
        // One pass over the drawn glyphs at a pen offset. The shadow
        // pass skips escapes without applying them (CG_DrawStringExt);
        // the text pass applies them when the style says so.
        let pass = |draw: &mut dyn Draw2d, offset: [f32; 2], apply: bool| {
            let mut pen = start_x;
            let mut drawn = 0usize;
            for span in color_spans(text, parse) {
                // A trailing escape at the natural end still
                // applies, as stock's loop reaches it; an escape
                // past a truncation cut does not.
                if cut && drawn >= count {
                    break;
                }
                match span {
                    Span::Color(index) => {
                        if apply && let Escapes::Apply(palette) = style.escapes {
                            let mut color = palette.0[index as usize];
                            color[3] = style.color[3];
                            draw.set_color(Some(color));
                        }
                    }
                    Span::Glyph(ch) => {
                        let quad = glyphs.glyph(ch);
                        if quad.visible {
                            let rect = crate::canvas::Rect {
                                x: pen + offset[0] + quad.offset[0] * style.scale,
                                y: pos[1] + offset[1] + quad.offset[1] * style.scale,
                                w: quad.size[0] * style.scale,
                                h: quad.size[1] * style.scale,
                            };
                            let p = layout.to_physical(rect);
                            draw.draw_pic(p.x, p.y, p.w, p.h, quad.st, quad.shader);
                        }
                        pen += quad.advance * style.scale;
                        drawn += 1;
                    }
                }
            }
        };
        if let Some(shadow) = style.shadow {
            draw.set_color(Some([
                shadow.rgb[0],
                shadow.rgb[1],
                shadow.rgb[2],
                style.color[3],
            ]));
            pass(
                draw,
                [
                    shadow.offset[0] * style.scale,
                    shadow.offset[1] * style.scale,
                ],
                false,
            );
        }
        draw.set_color(Some(style.color));
        pass(draw, [0.0, 0.0], true);
        draw.set_color(None);
        width
    }
}
