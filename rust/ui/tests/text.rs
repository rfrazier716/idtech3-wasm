//! Color escapes, glyph sources, shadows, alignment, truncation and
//! measurement.
//!
//! Oracles: `oracle_is_color_string` transcribes `Q_IsColorString` in
//! `engine/code/qcommon/q_shared.c` and `ColorIndex` in `q_shared.h`;
//! `oracle_draw_string_ext` transcribes `CG_DrawStringExt` and
//! `CG_DrawChar` in `engine/code/cgame/cg_drawtools.c` as a `Call`
//! sequence (stock charset, `g_color_table` from
//! `engine/code/qcommon/q_math.c`); `oracle_draw_strlen` transcribes
//! `CG_DrawStrlen`; `oracle_text_paint` transcribes the glyph math of
//! `Text_Paint` and `Text_Width` in `engine/code/ui/ui_main.c`.
//!
//! Scaffold: every case is a fill point. The fill writes each body and
//! removes its `#[ignore]`. Oracles are transcribed from the C named
//! here (C is the spec), never written from the crate docs.

mod common;

#[test]
#[ignore = "fill: all 256 follower bytes after ^, plus ^ at the end and before NUL: escape or glyph exactly as oracle_is_color_string"]
fn escape_rule_matches_q_is_color_string() {}

#[test]
#[ignore = "fill: ^0..^9, ^a..^z, ^A..^Z: palette index (c - '0') & 7 (^a red, ^8 black)"]
fn escape_index_matches_color_index() {}

#[test]
#[ignore = "fill: bytes after a NUL are neither drawn nor measured"]
fn nul_ends_the_text() {}

#[test]
#[ignore = "fill: Escapes::Literal: ^1 draws two glyphs and sets no color"]
fn literal_draws_every_byte() {}

#[test]
#[ignore = "fill: Palette::STOCK equals the eight g_color_table rows"]
fn palette_stock_matches_g_color_table() {}

#[test]
#[ignore = "fill: all 256 bytes through GridFont::stock: st bits equal the 0.0625 arithmetic, space and past-the-grid invisible but advancing"]
fn grid_glyph_matches_cg_draw_char() {}

#[test]
#[ignore = "fill: seeded strings with escapes, shadow on and off, force color (Strip) on and off, maxChars 0/3/all, Stretch at 640x480 and 1280x720: Call sequence equal to oracle_draw_string_ext"]
fn draw_text_matches_draw_string_ext() {}

#[test]
#[ignore = "fill: base alpha 0.5, ^3: set color is yellow rgb with alpha 0.5"]
fn escape_keeps_base_alpha() {}

#[test]
#[ignore = "fill: shadow quads all precede text quads, one shadow color set with base alpha, offset scaled by style.scale"]
fn shadow_is_one_pass_first() {}

#[test]
#[ignore = "fill: every draw_text ends with SetColor(None), also for empty text"]
fn color_reset_at_end() {}

#[test]
#[ignore = "fill: grid font at scale 1: measure_text == oracle_draw_strlen * cell width, escapes skipped, spaces counted"]
fn measure_matches_draw_strlen() {}

#[test]
#[ignore = "fill: Center and Right: first quad x = x - width/2 and x - width for colored text (stock strlen miscentering not kept)"]
fn alignment_uses_drawn_width() {}

#[test]
#[ignore = "fill: Truncate::Chars(n) with escapes interleaved: n glyphs drawn, escapes after the cut not applied"]
fn truncate_chars_counts_glyphs_not_escapes() {}

#[test]
#[ignore = "fill: Truncate::Width: last drawn glyph's advance ends at or before the width; width 0 draws nothing"]
fn truncate_width_stops_before_overflow() {}

#[test]
#[ignore = "fill: a synthetic contracts::Font: quad origin y - top*s, size image*s, advance x_skip*s, s = scale * glyph_scale, equal to oracle_text_paint"]
fn metric_font_matches_text_paint() {}

#[test]
#[ignore = "fill: a Font with fewer than 256 glyphs: bytes past the table draw nothing and advance 0, no panic"]
fn metric_font_missing_glyphs_are_invisible() {}

#[test]
#[ignore = "fill: draw_text's return equals measure_text for the same inputs over seeded strings"]
fn draw_text_returns_measure() {}
