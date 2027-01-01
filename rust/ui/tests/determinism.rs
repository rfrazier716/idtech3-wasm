//! Determinism: the same inputs give the same draw calls and replies.
//!
//! The crate has no clocks, randomness or statics; these cases pin it
//! by running each surface twice and comparing recorded output bit for
//! bit, plus a pinned FNV-1a digest of a fixed frame's draw-call
//! stream (counts fed as u64, floats by bits).

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::{CHARSET, Call, RecordingDraw, WHITE};
use ui::{
    Anchor, BarFill, Canvas, Feedback, FocusItem, FocusState, GridFont, ListState, Modifiers, Nav,
    PointerButton, Rect, Reply, ScreenStack, Shadow, SliderSpec, TextFieldState, TextStyle,
    UiInput, WidgetAction, step_slider, step_toggle,
};

struct CountingAlloc;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.set(ALLOCS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// One fixed HUD and menu frame.
fn draw_frame(draw: &mut RecordingDraw) {
    let font = GridFont::stock(CHARSET, [8.0, 16.0]);
    let mut canvas = Canvas::new(draw, [640.0, 480.0], Anchor::Center, WHITE);
    canvas.fill_rect(Rect::new(100.0, 80.0, 440.0, 320.0), [0.1, 0.1, 0.2, 0.9]);
    canvas.draw_border(Rect::new(100.0, 80.0, 440.0, 320.0), 2.0, [1.0; 4]);
    canvas.draw_text(
        &font,
        [320.0, 100.0],
        b"^3Settings ^7menu",
        &TextStyle {
            align: ui::Align::Center,
            shadow: Some(Shadow::STOCK),
            ..TextStyle::default()
        },
    );
    canvas.draw_bar(
        Rect::new(120.0, 360.0, 400.0, 12.0),
        0.625,
        BarFill::LeftToRight,
        [0.0, 1.0, 0.0, 1.0],
        Some([0.2, 0.2, 0.2, 1.0]),
    );
    canvas.set_anchor(Anchor::Left);
    canvas.draw_text(&font, [8.0, 460.0], b"hp ^2100", &TextStyle::default());
    canvas.set_anchor(Anchor::Right);
    canvas.draw_text(
        &font,
        [632.0, 460.0],
        b"armor 50",
        &TextStyle {
            align: ui::Align::Right,
            ..TextStyle::default()
        },
    );
}

fn digest_calls(calls: &[Call]) -> u64 {
    let mut hash = common::FNV_START;
    common::fnv(&mut hash, &(calls.len() as u64).to_le_bytes());
    for call in calls {
        match call {
            Call::SetColor(None) => common::fnv(&mut hash, &[0]),
            Call::SetColor(Some(color)) => {
                common::fnv(&mut hash, &[1]);
                for lane in color {
                    common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
                }
            }
            Call::Pic {
                x,
                y,
                w,
                h,
                st,
                shader,
            } => {
                common::fnv(&mut hash, &[2]);
                for lane in [x, y, w, h] {
                    common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
                }
                for lane in st {
                    common::fnv(&mut hash, &lane.to_bits().to_le_bytes());
                }
                common::fnv(&mut hash, &(shader.0 as i64).to_le_bytes());
            }
        }
    }
    hash
}

#[test]
fn same_frame_same_calls() {
    let mut a = RecordingDraw::new(1600, 900);
    let mut b = RecordingDraw::new(1600, 900);
    draw_frame(&mut a);
    draw_frame(&mut b);
    assert_eq!(a.calls, b.calls);
    assert_eq!(digest_calls(&a.calls), digest_calls(&b.calls));
    // Pinned digest of the fixed frame's draw-call stream.
    assert_eq!(digest_calls(&a.calls), 0xbe73_8ee0_e1f4_7053);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Main,
    Settings,
}

fn run_stream(seed: u64) -> (Vec<Reply>, FocusState, Vec<u8>, ListState, f32, bool, usize) {
    let items: Vec<FocusItem> = (0..5)
        .map(|i| FocusItem {
            rect: Rect::new(100.0, 100.0 + i as f32 * 24.0, 200.0, 20.0),
            grayed: i == 3,
            inactive: false,
            mouse_only: i == 4,
        })
        .collect();
    let mut focus = FocusState::first(&items);
    let mut field = TextFieldState::new(24, 12);
    let mut list = ListState::new(10);
    let mut slider = 5.0f32;
    let spec = SliderSpec {
        min: 0.0,
        max: 10.0,
        step: 1.0,
        track: Rect::new(100.0, 0.0, 80.0, 16.0),
    };
    let mut toggle = false;
    let mut stack = ScreenStack::new(8);
    stack.push(Screen::Main);
    let mut replies = Vec::new();
    let mut state = seed;
    for _ in 0..2000 {
        let r = common::lcg(&mut state);
        let input = match r % 12 {
            0 => UiInput::Nav(Nav::Up),
            1 => UiInput::Nav(Nav::Down),
            2 => UiInput::Nav(Nav::Left),
            3 => UiInput::Nav(Nav::Right),
            4 => UiInput::Nav(Nav::Accept),
            5 => UiInput::Char(b'a' + (r >> 8) as u8 % 26),
            6 => UiInput::Char(8),
            7 => UiInput::Wheel(if r % 24 == 7 { 1 } else { -1 }),
            8 => UiInput::Press(PointerButton::Primary),
            9 => UiInput::Nav(Nav::PageDown),
            10 => UiInput::Nav(Nav::End),
            _ => UiInput::Nav(Nav::Home),
        };
        replies.push(focus.navigate(&items, input, true));
        replies.push(field.step(input, Modifiers::default()));
        replies.push(list.step(60, input, Some((r >> 16) as usize % 60)));
        replies.push(step_slider(
            &mut slider,
            &spec,
            input,
            true,
            100.0 + (r >> 20) as f32 % 80.0,
        ));
        replies.push(step_toggle(&mut toggle, input, true));
        if r.is_multiple_of(97) {
            stack.push(Screen::Settings);
        }
        if r.is_multiple_of(89) {
            stack.pop();
        }
    }
    (
        replies,
        focus,
        field.buf.clone(),
        list,
        slider,
        toggle,
        stack.depth(),
    )
}

#[test]
fn same_input_stream_same_replies() {
    let a = run_stream(0xd37e);
    let b = run_stream(0xd37e);
    assert_eq!(a.0, b.0, "replies");
    assert_eq!(a.1, b.1, "focus");
    assert_eq!(a.2, b.2, "field");
    assert_eq!(a.3, b.3, "list");
    assert_eq!(a.4.to_bits(), b.4.to_bits(), "slider");
    assert_eq!(a.5, b.5, "toggle");
    assert_eq!(a.6, b.6, "stack depth");
    // The stream actually exercised the surfaces.
    assert!(a.0.iter().any(|r| r.feedback == Feedback::Moved));
    assert!(a.0.iter().any(|r| r.action == Some(WidgetAction::Submit)));
}

#[test]
fn no_alloc_in_draw_paths() {
    let mut draw = RecordingDraw::new(1600, 900);
    draw.calls.reserve(4096);
    draw_frame(&mut draw);
    draw.calls.clear();
    ALLOCS.set(0);
    draw_frame(&mut draw);
    assert_eq!(ALLOCS.get(), 0, "drawing allocated");
    assert!(!draw.calls.is_empty());
}
