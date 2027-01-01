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

mod common;

use common::{CHARSET, Call, RecordingDraw, WHITE};
use contracts::{Font, Glyph, ShaderHandle};
use ui::{
    Align, Canvas, Escapes, Glyphs, GridFont, MetricFont, Palette, Shadow, Span, TextStyle,
    Truncate, color_spans, measure_text,
};

/// Q_IsColorString: p[0] == '^', p[1] != 0, p[1] >= 0 as signed char,
/// isalnum(p[1]).
fn oracle_is_color_string(p: &[u8]) -> bool {
    if p.is_empty() || p[0] != b'^' {
        return false;
    }
    if p.len() < 2 || p[1] == 0 {
        return false;
    }
    if (p[1] as i8) < 0 {
        return false;
    }
    p[1].is_ascii_alphanumeric()
}

/// ColorIndex(c) = ((c - '0') & 7).
fn oracle_color_index(c: u8) -> usize {
    (c.wrapping_sub(b'0') & 7) as usize
}

/// g_color_table rows, transcribed from q_math.c.
const ORACLE_COLOR_TABLE: [[f32; 4]; 8] = [
    [0.0, 0.0, 0.0, 1.0],
    [1.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0],
    [1.0, 1.0, 0.0, 1.0],
    [0.0, 0.0, 1.0, 1.0],
    [0.0, 1.0, 1.0, 1.0],
    [1.0, 0.0, 1.0, 1.0],
    [1.0, 1.0, 1.0, 1.0],
];

/// CG_DrawChar under Stretch (CG_AdjustFrom640 scales, no bias).
#[allow(clippy::too_many_arguments)] // stock CG_DrawChar signature
fn oracle_draw_char(
    calls: &mut Vec<Call>,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    ch: u8,
    sx: f32,
    sy: f32,
) {
    if ch == b' ' {
        return;
    }
    let row = (ch >> 4) as f32;
    let col = (ch & 15) as f32;
    let frow = row * 0.0625;
    let fcol = col * 0.0625;
    let size = 0.0625f32;
    calls.push(Call::Pic {
        x: x as f32 * sx,
        y: y as f32 * sy,
        w: width as f32 * sx,
        h: height as f32 * sy,
        st: [fcol, frow, fcol + size, frow + size],
        shader: CHARSET,
    });
}

/// CG_DrawStringExt. `max_chars` is the loop bound directly; stock's
/// `<= 0` meaning "all" is the caller's 32767 here, since the crate
/// spells that Truncate::None and Chars(0) as zero glyphs.
#[allow(clippy::too_many_arguments)]
fn oracle_draw_string_ext(
    x: i32,
    y: i32,
    string: &[u8],
    set_color: [f32; 4],
    force_color: bool,
    shadow: bool,
    char_width: i32,
    char_height: i32,
    max_chars: i32,
    vid: (i32, i32),
) -> Vec<Call> {
    let sx = vid.0 as f32 / 640.0;
    let sy = vid.1 as f32 / 480.0;
    let mut calls = Vec::new();
    let end = string.iter().position(|&b| b == 0).unwrap_or(string.len());
    let s = &string[..end];
    if shadow {
        calls.push(Call::SetColor(Some([0.0, 0.0, 0.0, set_color[3]])));
        let mut xx = x;
        let mut cnt = 0;
        let mut i = 0;
        while i < s.len() && cnt < max_chars {
            if oracle_is_color_string(&s[i..]) {
                i += 2;
                continue;
            }
            oracle_draw_char(
                &mut calls,
                xx + 2,
                y + 2,
                char_width,
                char_height,
                s[i],
                sx,
                sy,
            );
            cnt += 1;
            xx += char_width;
            i += 1;
        }
    }
    calls.push(Call::SetColor(Some(set_color)));
    let mut xx = x;
    let mut cnt = 0;
    let mut i = 0;
    while i < s.len() && cnt < max_chars {
        if oracle_is_color_string(&s[i..]) {
            if !force_color {
                let mut color = ORACLE_COLOR_TABLE[oracle_color_index(s[i + 1])];
                color[3] = set_color[3];
                calls.push(Call::SetColor(Some(color)));
            }
            i += 2;
            continue;
        }
        oracle_draw_char(&mut calls, xx, y, char_width, char_height, s[i], sx, sy);
        xx += char_width;
        cnt += 1;
        i += 1;
    }
    calls.push(Call::SetColor(None));
    calls
}

/// CG_DrawStrlen: glyph count skipping escapes.
fn oracle_draw_strlen(s: &[u8]) -> usize {
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    let s = &s[..end];
    let mut count = 0;
    let mut i = 0;
    while i < s.len() {
        if oracle_is_color_string(&s[i..]) {
            i += 2;
        } else {
            count += 1;
            i += 1;
        }
    }
    count
}

fn draw(vid: (i32, i32), pos: [f32; 2], text: &[u8], style: &TextStyle) -> (Vec<Call>, f32) {
    let mut draw = RecordingDraw::new(vid.0, vid.1);
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    let width = {
        let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], ui::Anchor::Stretch, WHITE);
        canvas.draw_text(&font, pos, text, style)
    };
    (draw.calls, width)
}

#[test]
fn escape_rule_matches_q_is_color_string() {
    for follower in 0..=255u8 {
        let text = [b'^', follower, b'x'];
        let spans: Vec<Span> = color_spans(&text, true).collect();
        if oracle_is_color_string(&text) {
            assert_eq!(
                spans,
                vec![
                    Span::Color(oracle_color_index(follower) as u8),
                    Span::Glyph(b'x')
                ],
                "follower {follower}"
            );
        } else if follower == b'^' {
            // First ^ is a glyph; then ^x is itself an escape.
            assert_eq!(
                spans,
                vec![
                    Span::Glyph(b'^'),
                    Span::Color(oracle_color_index(b'x') as u8)
                ]
            );
        } else if follower == 0 {
            assert_eq!(spans, vec![Span::Glyph(b'^')], "NUL ends text");
        } else {
            assert_eq!(
                spans,
                vec![Span::Glyph(b'^'), Span::Glyph(follower), Span::Glyph(b'x')],
                "follower {follower}"
            );
        }
    }
    assert_eq!(
        color_spans(b"^", true).collect::<Vec<_>>(),
        vec![Span::Glyph(b'^')]
    );
    assert_eq!(
        color_spans(b"a^", true).collect::<Vec<_>>(),
        vec![Span::Glyph(b'a'), Span::Glyph(b'^')]
    );
}

#[test]
fn escape_index_matches_color_index() {
    for c in b'0'..=b'9' {
        let spans: Vec<Span> = color_spans(&[b'^', c], true).collect();
        assert_eq!(spans, vec![Span::Color(oracle_color_index(c) as u8)]);
    }
    for c in (b'a'..=b'z').chain(b'A'..=b'Z') {
        let spans: Vec<Span> = color_spans(&[b'^', c], true).collect();
        assert_eq!(
            spans,
            vec![Span::Color(oracle_color_index(c) as u8)],
            "^{}",
            c as char
        );
    }
    // ^a is red (index 1), ^8 is black (index 0).
    assert_eq!(color_spans(b"^a", true).next(), Some(Span::Color(1)));
    assert_eq!(color_spans(b"^8", true).next(), Some(Span::Color(0)));
}

#[test]
fn nul_ends_the_text() {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    let style = TextStyle::default();
    assert_eq!(measure_text(&font, b"ab\0cdef", &style), 16.0);
    let (calls, width) = draw((640, 480), [0.0, 0.0], b"ab\0cd", &style);
    assert_eq!(width, 16.0);
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Pic { .. }))
            .count(),
        2
    );
}

#[test]
fn literal_draws_every_byte() {
    let style = TextStyle {
        escapes: Escapes::Literal,
        ..TextStyle::default()
    };
    let (calls, width) = draw((640, 480), [0.0, 0.0], b"^1", &style);
    assert_eq!(width, 16.0, "two glyphs");
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Pic { .. }))
            .count(),
        2
    );
    let color_sets: Vec<_> = calls
        .iter()
        .filter(|c| matches!(c, Call::SetColor(Some(_))))
        .collect();
    assert_eq!(color_sets.len(), 1, "only the base color");
}

#[test]
fn palette_stock_matches_g_color_table() {
    assert_eq!(Palette::STOCK.0, ORACLE_COLOR_TABLE);
    // And the table in the C file still says so.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../engine/code/qcommon/q_math.c"
    );
    let text = std::fs::read_to_string(path).expect("q_math.c");
    let table = text.split("g_color_table[8]").nth(1).unwrap();
    let table = &table[..table.find("};").unwrap()];
    let numbers: Vec<f32> = table
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect();
    assert_eq!(numbers.len(), 32);
    for (i, row) in ORACLE_COLOR_TABLE.iter().enumerate() {
        assert_eq!(&numbers[i * 4..i * 4 + 4], row, "row {i}");
    }
}

#[test]
fn grid_glyph_matches_cg_draw_char() {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    for ch in 0..=255u8 {
        let quad = font.glyph(ch);
        let row = (ch >> 4) as f32;
        let col = (ch & 15) as f32;
        let expect_st = [
            col * 0.0625,
            row * 0.0625,
            col * 0.0625 + 0.0625,
            row * 0.0625 + 0.0625,
        ];
        assert_eq!(
            quad.st.map(f32::to_bits),
            expect_st.map(f32::to_bits),
            "ch {ch}"
        );
        assert_eq!(quad.advance, 8.0);
        assert_eq!(quad.size, [8.0, 16.0]);
        assert_eq!(quad.visible, ch != b' ', "space invisible but advancing");
    }
    // Past-the-grid bytes advance without drawing.
    let small = GridFont {
        shader: CHARSET,
        cols: 4,
        rows: 4,
        cell: [8.0, 16.0],
    };
    assert!(!small.glyph(16).visible);
    assert_eq!(small.glyph(16).advance, 8.0);
    assert!(small.glyph(15).visible);
}

#[test]
fn draw_text_matches_draw_string_ext() {
    let mut state = 0x7e57_u64;
    let alphabet: &[u8] = b"abcXYZ 019^!~";
    for vid in [(640, 480), (1280, 720)] {
        for round in 0..300 {
            let len = (common::lcg(&mut state) % 24) as usize;
            let text: Vec<u8> = (0..len)
                .map(|_| alphabet[(common::lcg(&mut state) as usize) % alphabet.len()])
                .collect();
            let shadow = round % 2 == 0;
            let force = round % 3 == 0;
            let (truncate, max_chars) = match round % 4 {
                0 => (Truncate::None, 32767),
                1 => (Truncate::Chars(3), 3),
                2 => (Truncate::Chars(0), 0),
                _ => (Truncate::Chars(7), 7),
            };
            let style = TextStyle {
                scale: 1.0,
                color: [0.9, 0.8, 0.7, 0.6],
                escapes: if force {
                    Escapes::Strip
                } else {
                    Escapes::Apply(Palette::STOCK)
                },
                shadow: if shadow { Some(Shadow::STOCK) } else { None },
                align: Align::Left,
                truncate,
            };
            let (calls, _) = draw(vid, [37.0, 91.0], &text, &style);
            let expect = oracle_draw_string_ext(
                37,
                91,
                &text,
                style.color,
                force,
                shadow,
                8,
                16,
                max_chars,
                vid,
            );
            assert_eq!(calls, expect, "vid {vid:?} text {text:?} round {round}");
        }
    }
}

#[test]
fn escape_keeps_base_alpha() {
    let style = TextStyle {
        color: [1.0, 1.0, 1.0, 0.5],
        ..TextStyle::default()
    };
    let (calls, _) = draw((640, 480), [0.0, 0.0], b"^3x", &style);
    assert!(
        calls.contains(&Call::SetColor(Some([1.0, 1.0, 0.0, 0.5]))),
        "yellow rgb, base alpha: {calls:?}"
    );
}

#[test]
fn shadow_is_one_pass_first() {
    let style = TextStyle {
        scale: 2.0,
        color: [1.0, 1.0, 1.0, 0.5],
        shadow: Some(Shadow::STOCK),
        ..TextStyle::default()
    };
    let (calls, _) = draw((640, 480), [10.0, 20.0], b"ab", &style);
    // Shadow color set once, two shadow quads offset by 2*scale, then
    // base color and the text quads.
    assert_eq!(calls[0], Call::SetColor(Some([0.0, 0.0, 0.0, 0.5])));
    let pics: Vec<[f32; 2]> = calls
        .iter()
        .filter_map(|c| match c {
            Call::Pic { x, y, .. } => Some([*x, *y]),
            _ => None,
        })
        .collect();
    assert_eq!(
        pics,
        vec![[14.0, 24.0], [30.0, 24.0], [10.0, 20.0], [26.0, 20.0]]
    );
    let shadow_sets = calls
        .iter()
        .filter(|c| **c == Call::SetColor(Some([0.0, 0.0, 0.0, 0.5])))
        .count();
    assert_eq!(shadow_sets, 1);
}

#[test]
fn color_reset_at_end() {
    for text in [&b""[..], b"x", b"^1^2", b"   "] {
        for shadow in [None, Some(Shadow::STOCK)] {
            let style = TextStyle {
                shadow,
                ..TextStyle::default()
            };
            let (calls, _) = draw((640, 480), [0.0, 0.0], text, &style);
            assert_eq!(calls.last(), Some(&Call::SetColor(None)), "{text:?}");
            assert_eq!(
                RecordingDraw {
                    display: RecordingDraw::new(640, 480).display,
                    calls
                }
                .final_color(),
                None
            );
        }
    }
}

#[test]
fn measure_matches_draw_strlen() {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    let style = TextStyle::default();
    let mut state = 0x57e1_u64;
    let alphabet: &[u8] = b"abc 019^zZ!";
    for _ in 0..1000 {
        let len = (common::lcg(&mut state) % 30) as usize;
        let text: Vec<u8> = (0..len)
            .map(|_| alphabet[(common::lcg(&mut state) as usize) % alphabet.len()])
            .collect();
        assert_eq!(
            measure_text(&font, &text, &style),
            oracle_draw_strlen(&text) as f32 * 8.0,
            "{text:?}"
        );
    }
}

#[test]
fn alignment_uses_drawn_width() {
    // "^1ab" draws 16 units; stock strlen centering would use 32.
    for (align, expect_x) in [
        (Align::Left, 320.0),
        (Align::Center, 312.0),
        (Align::Right, 304.0),
    ] {
        let style = TextStyle {
            align,
            ..TextStyle::default()
        };
        let (calls, width) = draw((640, 480), [320.0, 0.0], b"^1ab", &style);
        assert_eq!(width, 16.0);
        let first_x = calls.iter().find_map(|c| match c {
            Call::Pic { x, .. } => Some(*x),
            _ => None,
        });
        assert_eq!(first_x, Some(expect_x), "{align:?}");
    }
}

#[test]
fn truncate_chars_counts_glyphs_not_escapes() {
    let style = TextStyle {
        truncate: Truncate::Chars(2),
        ..TextStyle::default()
    };
    let (calls, width) = draw((640, 480), [0.0, 0.0], b"^1a^2b^3c", &style);
    assert_eq!(width, 16.0);
    assert_eq!(
        calls
            .iter()
            .filter(|c| matches!(c, Call::Pic { .. }))
            .count(),
        2
    );
    assert!(
        !calls.contains(&Call::SetColor(Some([1.0, 1.0, 0.0, 1.0]))),
        "^3 after the cut not applied: {calls:?}"
    );
    assert!(
        calls.contains(&Call::SetColor(Some([1.0, 0.0, 0.0, 1.0]))),
        "^1 applied"
    );
    assert!(
        calls.contains(&Call::SetColor(Some([0.0, 1.0, 0.0, 1.0]))),
        "^2 applied"
    );
    // Exactly n glyphs then an escape: stock's cnt < maxChars loop
    // stops before the escape, so no extra set_color is emitted.
    let (calls, width) = draw((640, 480), [0.0, 0.0], b"ab^1", &style);
    assert_eq!(width, 16.0);
    assert!(
        !calls.contains(&Call::SetColor(Some([1.0, 0.0, 0.0, 1.0]))),
        "^1 at the cut not applied: {calls:?}"
    );
    // Without truncation the trailing escape still applies, as
    // stock's loop reaches it.
    let (calls, _) = draw((640, 480), [0.0, 0.0], b"ab^1", &TextStyle::default());
    assert!(
        calls.contains(&Call::SetColor(Some([1.0, 0.0, 0.0, 1.0]))),
        "trailing ^1 applied without a cut"
    );
}

#[test]
fn truncate_width_stops_before_overflow() {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    for (width, expect) in [
        (0.0f32, 0.0f32),
        (7.0, 0.0),
        (8.0, 8.0),
        (20.0, 16.0),
        (100.0, 40.0),
    ] {
        let style = TextStyle {
            truncate: Truncate::Width(width),
            ..TextStyle::default()
        };
        assert_eq!(
            measure_text(&font, b"abcde", &style),
            expect,
            "width {width}"
        );
        let (calls, drawn) = draw((640, 480), [0.0, 0.0], b"abcde", &style);
        assert_eq!(drawn, expect);
        assert_eq!(
            calls
                .iter()
                .filter(|c| matches!(c, Call::Pic { .. }))
                .count(),
            (expect / 8.0) as usize
        );
    }
}

fn synthetic_font() -> Font {
    let glyphs = (0..256)
        .map(|i| Glyph {
            height: 12,
            top: 10,
            bottom: 2,
            pitch: 8,
            x_skip: 6 + (i % 5),
            image_width: 8,
            image_height: 12,
            s: 0.25,
            t: 0.5,
            s2: 0.375,
            t2: 0.75,
            shader: ShaderHandle(9),
            shader_name: [0; 32],
        })
        .collect();
    Font {
        glyphs,
        glyph_scale: 0.5,
        name: [0; 64],
    }
}

#[test]
fn metric_font_matches_text_paint() {
    // Text_Paint: useScale = scale * glyphScale; glyph at
    // (x, y - useScale*top), size image*useScale, advance
    // xSkip*useScale. Exact-binary values, so bits compare.
    let font = synthetic_font();
    let metric = MetricFont { font: &font };
    let style = TextStyle {
        scale: 2.0,
        ..TextStyle::default()
    };
    // Text_Width: sum of xSkip * useScale (useScale = 1.0 here).
    let expect_width: f32 = b"abc".iter().map(|&c| (6 + (c % 5)) as f32).sum();
    assert_eq!(measure_text(&metric, b"abc", &style), expect_width);
    let mut draw = RecordingDraw::new(640, 480);
    {
        let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], ui::Anchor::Stretch, WHITE);
        canvas.draw_text(&metric, [100.0, 50.0], b"a", &style);
    }
    let pics = draw.pics();
    assert_eq!(pics.len(), 1);
    if let Call::Pic {
        x,
        y,
        w,
        h,
        st,
        shader,
    } = pics[0]
    {
        assert_eq!([x, y, w, h], [100.0, 50.0 - 10.0, 8.0, 12.0]);
        assert_eq!(st, [0.25, 0.5, 0.375, 0.75]);
        assert_eq!(shader, ShaderHandle(9));
    }
}

#[test]
fn metric_font_missing_glyphs_are_invisible() {
    let mut font = synthetic_font();
    font.glyphs.truncate(64);
    let metric = MetricFont { font: &font };
    let quad = metric.glyph(b'z');
    assert!(!quad.visible);
    assert_eq!(quad.advance, 0.0);
    let style = TextStyle::default();
    assert_eq!(measure_text(&metric, b"z", &style), 0.0);
    let mut draw = RecordingDraw::new(640, 480);
    {
        let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], ui::Anchor::Stretch, WHITE);
        canvas.draw_text(&metric, [0.0, 0.0], b"z", &style);
    }
    assert!(draw.pics().is_empty());
}

#[test]
fn draw_text_returns_measure() {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    let mut state = 0xd12a_u64;
    let alphabet: &[u8] = b"abc 019^zZ!";
    for round in 0..500 {
        let len = (common::lcg(&mut state) % 30) as usize;
        let text: Vec<u8> = (0..len)
            .map(|_| alphabet[(common::lcg(&mut state) as usize) % alphabet.len()])
            .collect();
        let style = TextStyle {
            scale: [0.5, 1.0, 2.0][round % 3],
            truncate: [Truncate::None, Truncate::Chars(4), Truncate::Width(30.0)][round % 3],
            align: [Align::Left, Align::Center, Align::Right][round % 3],
            ..TextStyle::default()
        };
        let (_, drawn) = draw((1280, 720), [320.0, 100.0], &text, &style);
        assert_eq!(
            drawn.to_bits(),
            measure_text(&font, &text, &style).to_bits(),
            "{text:?}"
        );
    }
}
