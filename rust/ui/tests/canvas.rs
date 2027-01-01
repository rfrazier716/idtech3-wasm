//! Canvas layout, inverse projection and shape drawing.
//!
//! Oracles: `oracle_ui_layout` transcribes `UI_Init` and
//! `UI_AdjustFrom640` in `engine/code/q3_ui/ui_atoms.c` in f32 (QVM);
//! `oracle_cg_adjust` transcribes `CG_AdjustFrom640`, and the shape
//! oracles `CG_FillRect`, `CG_DrawRect`, `CG_DrawTopBottom`,
//! `CG_DrawSides` and `CG_DrawPic`, in `engine/code/cgame/cg_drawtools.c`,
//! as `Call` sequences over `common::RecordingDraw`.

mod common;

use common::{Call, DISPLAYS, RecordingDraw, WHITE};
use ui::{Anchor, BarFill, Canvas, CanvasLayout, DisplayConfig, Rect, ShaderHandle};

fn display(w: i32, h: i32) -> DisplayConfig {
    RecordingDraw::new(w, h).display
}

/// UI_Init (ui_atoms.c): xscale = vidWidth * (1.0/640.0), yscale =
/// vidHeight * (1.0/480.0); wider than 4:3 sets bias and xscale=yscale.
fn oracle_ui_layout(vid_w: i32, vid_h: i32) -> ([f32; 2], [f32; 2]) {
    let mut xscale = vid_w as f32 * (1.0 / 640.0);
    let yscale = vid_h as f32 * (1.0 / 480.0);
    let mut bias = 0.0f32;
    if vid_w * 480 > vid_h * 640 {
        bias = 0.5 * (vid_w as f32 - vid_h as f32 * (640.0 / 480.0));
        xscale = yscale;
    }
    ([xscale, yscale], [bias, 0.0])
}

/// CG_AdjustFrom640 with screenXScale = vidWidth / 640.0 and
/// screenYScale = vidHeight / 480.0 (cg_main.c), applied to a rect.
fn oracle_cg_adjust(vid_w: i32, vid_h: i32, r: Rect) -> Rect {
    let sx = vid_w as f32 / 640.0;
    let sy = vid_h as f32 / 480.0;
    Rect::new(r.x * sx, r.y * sy, r.w * sx, r.h * sy)
}

fn bits(v: [f32; 2]) -> [u32; 2] {
    [v[0].to_bits(), v[1].to_bits()]
}

#[test]
fn center_matches_ui_adjust_from_640() {
    for (w, h) in DISPLAYS {
        let layout = CanvasLayout::new(&display(w, h), [640.0, 480.0], Anchor::Center);
        let (scale, bias) = oracle_ui_layout(w, h);
        assert_eq!(bits(layout.scale), bits(scale), "{w}x{h} scale");
        assert_eq!(bits(layout.bias), bits(bias), "{w}x{h} bias");
        let r = Rect::new(37.0, 91.0, 123.0, 45.0);
        let p = layout.to_physical(r);
        assert_eq!(p.x.to_bits(), (r.x * scale[0] + bias[0]).to_bits());
        assert_eq!(p.y.to_bits(), (r.y * scale[1]).to_bits());
        assert_eq!(p.w.to_bits(), (r.w * scale[0]).to_bits());
        assert_eq!(p.h.to_bits(), (r.h * scale[1]).to_bits());
    }
}

#[test]
fn stretch_matches_cg_adjust_from_640() {
    for (w, h) in DISPLAYS {
        let layout = CanvasLayout::new(&display(w, h), [640.0, 480.0], Anchor::Stretch);
        assert_eq!(layout.bias, [0.0, 0.0]);
        let r = Rect::new(37.0, 91.0, 123.0, 45.0);
        assert_eq!(layout.to_physical(r), oracle_cg_adjust(w, h, r), "{w}x{h}");
    }
}

#[test]
fn left_and_right_pin_the_edges() {
    for (w, h) in DISPLAYS {
        let d = display(w, h);
        let left = CanvasLayout::new(&d, [640.0, 480.0], Anchor::Left);
        let center = CanvasLayout::new(&d, [640.0, 480.0], Anchor::Center);
        let right = CanvasLayout::new(&d, [640.0, 480.0], Anchor::Right);
        assert_eq!(left.scale, center.scale);
        assert_eq!(right.scale, center.scale);
        if w * 480 > h * 640 {
            assert_eq!(left.bias[0], 0.0);
            assert_eq!(right.bias[0].to_bits(), (center.bias[0] * 2.0).to_bits());
            let edge = right.to_physical(Rect::new(640.0, 0.0, 0.0, 0.0));
            assert!((edge.x - w as f32).abs() <= 1.0, "{w}x{h} edge {}", edge.x);
            assert_eq!(left.to_physical(Rect::new(0.0, 0.0, 0.0, 0.0)).x, 0.0);
        }
    }
}

#[test]
fn narrow_display_falls_back_to_stretch() {
    for (w, h) in [(1280, 1024), (720, 1280)] {
        let d = display(w, h);
        let stretch = CanvasLayout::new(&d, [640.0, 480.0], Anchor::Stretch);
        for anchor in [Anchor::Left, Anchor::Center, Anchor::Right] {
            let layout = CanvasLayout::new(&d, [640.0, 480.0], anchor);
            assert_eq!(layout.bias, [0.0, 0.0], "{anchor:?}");
            assert_eq!(bits(layout.scale), bits(stretch.scale), "{anchor:?}");
            // Exact virtual y edge, not h / (h * (1/480)) rounding.
            assert_eq!(layout.visible().h, 480.0);
            assert_eq!(layout.visible().y, 0.0);
        }
    }
}

#[test]
fn other_virtual_sizes_generalize() {
    for virtual_size in [[1280.0, 720.0], [320.0, 240.0]] {
        for (w, h) in DISPLAYS {
            let layout = CanvasLayout::new(&display(w, h), virtual_size, Anchor::Center);
            let (dw, dh) = (w as f32, h as f32);
            let (vw, vh) = (virtual_size[0], virtual_size[1]);
            let xscale = dw * (1.0 / vw);
            let yscale = dh * (1.0 / vh);
            let (scale, bias) = if dw * vh > dh * vw {
                ([yscale, yscale], 0.5 * (dw - dh * (vw / vh)))
            } else {
                ([xscale, yscale], 0.0)
            };
            assert_eq!(bits(layout.scale), bits(scale), "{w}x{h} {virtual_size:?}");
            assert_eq!(layout.bias[0].to_bits(), bias.to_bits());
        }
    }
    let layout = CanvasLayout::new(&display(1600, 900), [640.0, 480.0], Anchor::Center);
    let (scale, bias) = oracle_ui_layout(1600, 900);
    assert_eq!(bits(layout.scale), bits(scale));
    assert_eq!(bits(layout.bias), bits(bias));
}

#[test]
fn to_virtual_inverts_to_physical() {
    let mut state = 0xc0ffee_u64;
    for (w, h) in DISPLAYS {
        for anchor in [Anchor::Left, Anchor::Center, Anchor::Right, Anchor::Stretch] {
            let layout = CanvasLayout::new(&display(w, h), [640.0, 480.0], anchor);
            for _ in 0..200 {
                let p = [
                    (common::lcg(&mut state) % 20001) as f32 / 10.0 - 500.0,
                    (common::lcg(&mut state) % 20001) as f32 / 10.0 - 500.0,
                ];
                let phys = layout.to_physical(Rect::new(p[0], p[1], 0.0, 0.0));
                let back = layout.to_virtual([phys.x, phys.y]);
                for axis in 0..2 {
                    let tol = 0.001 + p[axis].abs() * 1e-6;
                    assert!(
                        (back[axis] - p[axis]).abs() <= tol,
                        "{w}x{h} {anchor:?} {p:?} -> {back:?}"
                    );
                }
            }
            let v = layout.visible();
            assert_eq!(layout.to_virtual([0.0, 0.0]), [v.x, v.y]);
            let br = layout.to_virtual([w as f32, h as f32]);
            assert!((br[0] - (v.x + v.w)).abs() <= 0.001);
            assert!((br[1] - (v.y + v.h)).abs() <= 0.001);
        }
    }
}

#[test]
fn visible_covers_the_display() {
    let layout = CanvasLayout::new(&display(1600, 900), [640.0, 480.0], Anchor::Center);
    let v = layout.visible();
    assert_eq!(v.x.to_bits(), (-layout.bias[0] / layout.scale[0]).to_bits());
    assert!((v.x + v.w - (640.0 + layout.bias[0] / layout.scale[0])).abs() <= 0.001);
    assert_eq!(v.y, 0.0);
    assert_eq!(v.h, 480.0, "exact virtual y edge");
    for (w, h, anchor) in [
        (1600, 900, Anchor::Stretch),
        (800, 600, Anchor::Center),
        (640, 480, Anchor::Left),
    ] {
        let v = CanvasLayout::new(&display(w, h), [640.0, 480.0], anchor).visible();
        assert_eq!([v.x, v.y], [0.0, 0.0], "{w}x{h} {anchor:?}");
        assert!(
            (v.w - 640.0).abs() <= 0.001 && v.h == 480.0,
            "{w}x{h} {anchor:?} {v:?}"
        );
    }
}

#[test]
fn degenerate_display_never_nans() {
    for (w, h, virtual_size) in [
        (0, 480, [640.0, 480.0]),
        (640, 0, [640.0, 480.0]),
        (-640, 480, [640.0, 480.0]),
        (640, -480, [640.0, 480.0]),
        (640, 480, [0.0, 480.0]),
        (640, 480, [640.0, f32::NAN]),
        (640, 480, [f32::INFINITY, 480.0]),
        // Positive but subnormal: 1.0 / vw is infinite, so the scale
        // would be infinite and coordinates NaN.
        (640, 480, [1e-45, 480.0]),
        (640, 480, [640.0, 1e-45]),
    ] {
        let layout = CanvasLayout::new(&display(w, h), virtual_size, Anchor::Center);
        assert_eq!(layout.scale, [0.0, 0.0], "{w}x{h} {virtual_size:?}");
        assert_eq!(layout.to_virtual([100.0, 100.0]), [0.0, 0.0]);
        let mut draw = RecordingDraw::new(w, h);
        {
            let mut canvas = Canvas::new(&mut draw, virtual_size, Anchor::Center, WHITE);
            canvas.fill_rect(Rect::new(10.0, 10.0, 50.0, 50.0), [1.0; 4]);
        }
        for call in draw.pics() {
            if let Call::Pic { x, y, w, h, .. } = call {
                assert!(x.is_finite() && y.is_finite() && w == 0.0 && h == 0.0);
            }
        }
    }
}

#[test]
fn fill_rect_matches_cg_fill_rect() {
    let mut draw = RecordingDraw::new(1280, 720);
    let color = [0.25, 0.5, 0.75, 1.0];
    let rect = Rect::new(37.0, 91.0, 123.0, 45.0);
    {
        let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], Anchor::Stretch, WHITE);
        canvas.fill_rect(rect, color);
    }
    let p = oracle_cg_adjust(1280, 720, rect);
    assert_eq!(
        draw.calls,
        vec![
            Call::SetColor(Some(color)),
            Call::Pic {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
                st: [0.0; 4],
                shader: WHITE
            },
            Call::SetColor(None),
        ]
    );
}

#[test]
fn draw_border_matches_cg_draw_rect() {
    for (w, h, anchor) in [(1280, 720, Anchor::Stretch), (1600, 900, Anchor::Center)] {
        let mut draw = RecordingDraw::new(w, h);
        let rect = Rect::new(37.0, 91.0, 123.0, 45.0);
        let size = 3.0f32;
        let layout = CanvasLayout::new(&display(w, h), [640.0, 480.0], anchor);
        {
            let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], anchor, WHITE);
            canvas.draw_border(rect, size, [1.0, 0.0, 0.0, 1.0]);
        }
        let p = layout.to_physical(rect);
        let size_y = size * layout.scale[1];
        let size_x = size * layout.scale[0];
        let side_y = (rect.y + size) * layout.scale[1] + layout.bias[1];
        let side_h = (rect.h - size * 2.0) * layout.scale[1];
        let quad = |x, y, qw, qh| Call::Pic {
            x,
            y,
            w: qw,
            h: qh,
            st: [0.0; 4],
            shader: WHITE,
        };
        assert_eq!(
            draw.calls,
            vec![
                Call::SetColor(Some([1.0, 0.0, 0.0, 1.0])),
                quad(p.x, p.y, p.w, size_y),
                quad(p.x, p.y + p.h - size_y, p.w, size_y),
                quad(p.x, side_y, size_x, side_h),
                quad(p.x + p.w - size_x, side_y, size_x, side_h),
                Call::SetColor(None),
            ],
            "{w}x{h} {anchor:?}"
        );
    }
}

#[test]
fn draw_pic_matches_cg_draw_pic() {
    let mut draw = RecordingDraw::new(1280, 720);
    let shader = ShaderHandle(7);
    let rect = Rect::new(10.0, 20.0, 30.0, 40.0);
    {
        let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], Anchor::Stretch, WHITE);
        canvas.draw_pic(rect, shader);
        canvas.draw_pic_st(rect, [0.1, 0.2, 0.3, 0.4], shader);
    }
    let p = oracle_cg_adjust(1280, 720, rect);
    assert_eq!(
        draw.calls,
        vec![
            Call::Pic {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
                st: [0.0, 0.0, 1.0, 1.0],
                shader
            },
            Call::Pic {
                x: p.x,
                y: p.y,
                w: p.w,
                h: p.h,
                st: [0.1, 0.2, 0.3, 0.4],
                shader
            },
        ]
    );
}

#[test]
fn bar_fills_each_direction() {
    let rect = Rect::new(100.0, 100.0, 200.0, 40.0);
    for direction in [
        BarFill::LeftToRight,
        BarFill::RightToLeft,
        BarFill::BottomToTop,
        BarFill::TopToBottom,
    ] {
        for fraction in [0.0f32, 0.25, 1.0] {
            let mut draw = RecordingDraw::new(640, 480);
            {
                let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], Anchor::Stretch, WHITE);
                canvas.draw_bar(
                    rect,
                    fraction,
                    direction,
                    [0.0, 1.0, 0.0, 1.0],
                    Some([0.2; 4]),
                );
            }
            let pics = draw.pics();
            assert_eq!(
                pics[0],
                Call::Pic {
                    x: 100.0,
                    y: 100.0,
                    w: 200.0,
                    h: 40.0,
                    st: [0.0; 4],
                    shader: WHITE
                }
            );
            if fraction == 0.0 {
                assert_eq!(pics.len(), 1, "{direction:?} zero draws no fill");
                continue;
            }
            assert_eq!(pics.len(), 2);
            let expect = match direction {
                BarFill::LeftToRight => [100.0, 100.0, 200.0 * fraction, 40.0],
                BarFill::RightToLeft => [
                    100.0 + 200.0 * (1.0 - fraction),
                    100.0,
                    200.0 * fraction,
                    40.0,
                ],
                BarFill::BottomToTop => [
                    100.0,
                    100.0 + 40.0 * (1.0 - fraction),
                    200.0,
                    40.0 * fraction,
                ],
                BarFill::TopToBottom => [100.0, 100.0, 200.0, 40.0 * fraction],
            };
            if let Call::Pic { x, y, w, h, .. } = pics[1] {
                assert_eq!([x, y, w, h], expect, "{direction:?} {fraction}");
            }
        }
    }
}

#[test]
fn bar_fraction_is_clamped() {
    let rect = Rect::new(0.0, 0.0, 200.0, 40.0);
    for (fraction, expect_w) in [
        (-1.0f32, None),
        (2.0, Some(200.0)),
        (f32::NAN, None),
        (f32::INFINITY, Some(200.0)),
        (f32::NEG_INFINITY, None),
    ] {
        let mut draw = RecordingDraw::new(640, 480);
        {
            let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], Anchor::Stretch, WHITE);
            canvas.draw_bar(rect, fraction, BarFill::LeftToRight, [1.0; 4], None);
        }
        let pics = draw.pics();
        match expect_w {
            None => assert!(pics.is_empty(), "{fraction} draws nothing"),
            Some(w) => {
                assert_eq!(pics.len(), 1);
                if let Call::Pic { w: got, h, .. } = pics[0] {
                    assert_eq!(got, w);
                    assert!(got >= 0.0 && h >= 0.0 && got.is_finite());
                }
            }
        }
    }
}

#[test]
fn set_anchor_rebuilds_without_host_reads() {
    let mut draw = RecordingDraw::new(1600, 900);
    let mut canvas = Canvas::new(&mut draw, [640.0, 480.0], Anchor::Center, WHITE);
    for anchor in [Anchor::Left, Anchor::Right, Anchor::Center, Anchor::Stretch] {
        canvas.set_anchor(anchor);
        assert_eq!(canvas.anchor(), anchor);
        assert_eq!(
            *canvas.layout(),
            CanvasLayout::new(&display(1600, 900), [640.0, 480.0], anchor)
        );
    }
}

#[test]
fn rect_contains_is_edge_inclusive() {
    let r = Rect::new(10.0, 20.0, 30.0, 40.0);
    for p in [
        [10.0, 20.0],
        [40.0, 20.0],
        [10.0, 60.0],
        [40.0, 60.0],
        [25.0, 40.0],
        [10.0, 40.0],
        [40.0, 40.0],
    ] {
        assert!(r.contains(p), "{p:?} inside");
    }
    for p in [
        [9.999, 40.0],
        [40.001, 40.0],
        [25.0, 19.999],
        [25.0, 60.001],
        [f32::NAN, 40.0],
        [25.0, f32::NAN],
    ] {
        assert!(!r.contains(p), "{p:?} outside");
    }
}
