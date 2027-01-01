//! Plays the game consumer end to end.
//!
//! A test `ClientGame`-shaped struct owns a `ScreenStack` of its own
//! screen enum, a `FocusState` per screen, a `TextFieldState` (player
//! name), a `ListState` (server rows from a fake list), a slider value
//! and a toggle, plus a `PointerCursor`. Its `shell_frame` builds a
//! `Canvas` over a `RecordingDraw` at 640x480 Center and draws the top
//! screen; its `key_event` decodes with `decode_stock` and routes
//! widget first, then focus, exactly as a game would; its
//! `pointer_event` moves the cursor and calls `pointer_moved`. Host
//! calls the game would make (catcher, cursor mode, commands, sounds)
//! are recorded as the test game's own log from `StackChange`,
//! `WidgetAction` and `Feedback`; the crate makes none. Its
//! `session_frame` draws a HUD with left-, center- and right-anchored
//! elements on a 1600x900 display.

mod common;

use common::{CHARSET, Call, RecordingDraw, WHITE};
use ui::{
    Anchor, BarFill, Canvas, CanvasLayout, Feedback, FocusItem, FocusState, GridFont, ListState,
    Modifiers, Nav, PointerCursor, Rect, ScreenStack, Shadow, SliderSpec, StackChange,
    TextFieldState, TextStyle, UiInput, WidgetAction, decode_stock, step_button, step_slider,
    step_toggle,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Main,
    Settings,
}

struct Game {
    stack: ScreenStack<Screen>,
    main_focus: FocusState,
    settings_focus: FocusState,
    name: TextFieldState,
    servers: ListState,
    volume: f32,
    fullscreen: bool,
    cursor: PointerCursor,
    log: Vec<String>,
    clipboard: Vec<u8>,
}

// Main items: 0 Settings button, 1 Quit button.
// Settings items: 0 slider, 1 toggle, 2 name field, 3 Back button.
fn main_items() -> [FocusItem; 2] {
    [
        FocusItem {
            rect: Rect::new(220.0, 200.0, 200.0, 24.0),
            ..Default::default()
        },
        FocusItem {
            rect: Rect::new(220.0, 240.0, 200.0, 24.0),
            ..Default::default()
        },
    ]
}

fn settings_items() -> [FocusItem; 4] {
    [
        FocusItem {
            rect: Rect::new(220.0, 160.0, 200.0, 24.0),
            ..Default::default()
        },
        FocusItem {
            rect: Rect::new(220.0, 200.0, 200.0, 24.0),
            ..Default::default()
        },
        FocusItem {
            rect: Rect::new(220.0, 240.0, 200.0, 24.0),
            ..Default::default()
        },
        FocusItem {
            rect: Rect::new(220.0, 280.0, 200.0, 24.0),
            ..Default::default()
        },
    ]
}

impl Game {
    fn new() -> Self {
        Self {
            stack: ScreenStack::new(ScreenStack::<Screen>::STOCK_DEPTH),
            main_focus: FocusState::first(&main_items()),
            settings_focus: FocusState::first(&settings_items()),
            name: TextFieldState::new(24, 16),
            servers: ListState::new(10),
            volume: 5.0,
            fullscreen: false,
            cursor: PointerCursor {
                pos: [320.0, 240.0],
            },
            log: Vec::new(),
            clipboard: b"pasted".to_vec(),
        }
    }

    fn on_stack_change(&mut self, change: StackChange) {
        match change {
            StackChange::Opened => self.log.push("catcher on".into()),
            StackChange::Emptied => self.log.push("catcher off".into()),
            other => self.log.push(format!("stack {other:?}")),
        }
    }

    fn key_event(&mut self, key: i32) {
        let Some(input) = decode_stock(common::press(key)) else {
            return;
        };
        let Some(screen) = self.stack.top().copied() else {
            if input == UiInput::Nav(Nav::Cancel) {
                let change = self.stack.push(Screen::Main);
                self.on_stack_change(change);
            }
            return;
        };
        // Widget first, then focus, as Menu_DefaultKey routes.
        let reply = match screen {
            Screen::Main => {
                let items = main_items();
                let hovered = self.main_focus.pointer;
                let reply = step_button(input, hovered);
                if reply.action == Some(WidgetAction::Activate)
                    && self.main_focus.activates(&items, input)
                {
                    match self.main_focus.active {
                        0 => {
                            let change = self.stack.push(Screen::Settings);
                            self.on_stack_change(change);
                        }
                        _ => self.log.push("command quit".into()),
                    }
                    self.log.push("sound move".into());
                    return;
                }
                if reply.handled() {
                    reply
                } else {
                    self.main_focus.navigate(&items, input, true)
                }
            }
            Screen::Settings => {
                let items = settings_items();
                let hovered = self.settings_focus.pointer;
                let spec = SliderSpec {
                    min: 0.0,
                    max: 10.0,
                    step: 1.0,
                    track: Rect::new(240.0, 160.0, 160.0, 24.0),
                };
                let reply = match self.settings_focus.active {
                    0 => step_slider(&mut self.volume, &spec, input, hovered, self.cursor.pos[0]),
                    1 => step_toggle(&mut self.fullscreen, input, hovered),
                    2 => self.name.step(input, Modifiers::default()),
                    _ => step_button(input, hovered),
                };
                match reply.action {
                    Some(WidgetAction::Value(v)) => self.log.push(format!("cvar volume {v}")),
                    Some(WidgetAction::Toggle(v)) => self.log.push(format!("cvar fullscreen {v}")),
                    Some(WidgetAction::PasteRequested) => {
                        let bytes = self.clipboard.clone();
                        self.name.paste(&bytes);
                        self.log.push("clipboard read".into());
                    }
                    Some(WidgetAction::Submit) => self
                        .log
                        .push(format!("name {}", String::from_utf8_lossy(&self.name.buf))),
                    Some(WidgetAction::Activate)
                        if self.settings_focus.activates(&items, input) =>
                    {
                        let change = self.stack.pop();
                        self.on_stack_change(change);
                        return;
                    }
                    _ => {}
                }
                if reply.handled() {
                    reply
                } else {
                    self.settings_focus.navigate(&items, input, true)
                }
            }
        };
        if reply.action == Some(WidgetAction::Cancel) {
            let change = self.stack.pop();
            self.on_stack_change(change);
            self.log.push("sound out".into());
        } else if reply.feedback == Feedback::Moved {
            self.log.push("sound move".into());
        }
    }

    fn pointer_event(&mut self, dx: i32, dy: i32, layout: &CanvasLayout) {
        self.cursor.apply(ui::PointerEvent { dx, dy }, layout, 1.0);
        match self.stack.top() {
            Some(Screen::Main) => {
                self.main_focus
                    .pointer_moved(&main_items(), self.cursor.pos);
            }
            Some(Screen::Settings) => {
                self.settings_focus
                    .pointer_moved(&settings_items(), self.cursor.pos);
            }
            None => {}
        }
    }

    fn shell_frame(&mut self, draw: &mut RecordingDraw) {
        let font = GridFont::stock(CHARSET, [8.0, 16.0]);
        let mut canvas = Canvas::new(draw, [640.0, 480.0], Anchor::Center, WHITE);
        canvas.fill_rect(Rect::new(180.0, 120.0, 280.0, 260.0), [0.1, 0.1, 0.2, 0.9]);
        canvas.draw_border(Rect::new(180.0, 120.0, 280.0, 260.0), 2.0, [1.0; 4]);
        match self.stack.top() {
            Some(Screen::Main) => {
                canvas.draw_text(
                    &font,
                    [320.0, 140.0],
                    b"Main",
                    &TextStyle {
                        align: ui::Align::Center,
                        ..TextStyle::default()
                    },
                );
                canvas.draw_text(&font, [228.0, 204.0], b"Settings", &TextStyle::default());
                canvas.draw_text(&font, [228.0, 244.0], b"Quit", &TextStyle::default());
            }
            Some(Screen::Settings) => {
                canvas.draw_text(
                    &font,
                    [320.0, 140.0],
                    b"Settings",
                    &TextStyle {
                        align: ui::Align::Center,
                        ..TextStyle::default()
                    },
                );
                canvas.draw_bar(
                    Rect::new(240.0, 164.0, 160.0, 16.0),
                    self.volume / 10.0,
                    BarFill::LeftToRight,
                    [0.0, 1.0, 0.0, 1.0],
                    Some([0.2; 4]),
                );
                let name = self.name.buf.clone();
                canvas.draw_text(&font, [228.0, 244.0], &name, &TextStyle::default());
            }
            None => {}
        }
    }

    fn session_frame(&mut self, draw: &mut RecordingDraw) {
        let font = GridFont::stock(CHARSET, [8.0, 16.0]);
        let mut canvas = Canvas::new(draw, [640.0, 480.0], Anchor::Left, WHITE);
        canvas.fill_rect(Rect::new(0.0, 440.0, 120.0, 40.0), [0.0, 0.0, 0.0, 0.5]);
        canvas.set_anchor(Anchor::Center);
        canvas.fill_rect(Rect::new(318.0, 238.0, 4.0, 4.0), [1.0; 4]);
        canvas.draw_text(
            &font,
            [320.0, 200.0],
            b"^1Fotonix",
            &TextStyle {
                align: ui::Align::Center,
                shadow: Some(Shadow::STOCK),
                ..TextStyle::default()
            },
        );
        canvas.set_anchor(Anchor::Right);
        canvas.fill_rect(Rect::new(520.0, 440.0, 120.0, 40.0), [0.0, 0.0, 0.0, 0.5]);
    }
}

const K_ESCAPE: i32 = 27;
const K_ENTER: i32 = 13;
const K_DOWN: i32 = 133;
const K_UP: i32 = 132;
const K_RIGHT: i32 = 135;
const K_LEFT: i32 = 134;
const K_MOUSE1: i32 = 178;
const K_BACKSPACE: i32 = 127;
const K_HOME: i32 = 143;
const K_END: i32 = 144;
const K_PGDN: i32 = 141;
const K_MWHEELDOWN: i32 = 183;

#[test]
fn shell_menu_flow() {
    let mut game = Game::new();
    game.key_event(K_ESCAPE);
    assert_eq!(game.stack.top(), Some(&Screen::Main));
    game.key_event(K_DOWN);
    assert_eq!(game.main_focus.active, 1);
    game.key_event(K_UP);
    assert_eq!(game.main_focus.active, 0);
    game.key_event(K_ENTER);
    assert_eq!(game.stack.top(), Some(&Screen::Settings));
    // Slider by keys.
    game.key_event(K_RIGHT);
    game.key_event(K_RIGHT);
    game.key_event(K_LEFT);
    assert_eq!(game.volume, 6.0);
    // Toggle.
    game.key_event(K_DOWN);
    game.key_event(K_ENTER);
    assert!(game.fullscreen);
    // Escape back to Main, then out of the shell.
    game.key_event(K_ESCAPE);
    assert_eq!(game.stack.top(), Some(&Screen::Main));
    game.key_event(K_ESCAPE);
    assert!(game.stack.is_empty());
    assert_eq!(
        game.log,
        [
            "catcher on",
            "sound move",
            "sound move",
            "stack Pushed",
            "sound move",
            "cvar volume 6",
            "sound move",
            "cvar volume 7",
            "sound move",
            "cvar volume 6",
            "sound move",
            "sound move",
            "cvar fullscreen true",
            "sound move",
            "stack Popped",
            "sound out",
            "catcher off",
            "sound out",
        ]
    );
    // A frame draws without touching the log.
    let mut draw = RecordingDraw::new(1280, 720);
    game.key_event(K_ESCAPE);
    let log_len = game.log.len();
    game.shell_frame(&mut draw);
    assert_eq!(game.log.len(), log_len);
    assert!(!draw.pics().is_empty());
}

#[test]
fn pointer_clicks_hit_what_is_drawn() {
    for (w, h) in [(1600, 900), (1280, 720)] {
        let mut game = Game::new();
        game.key_event(K_ESCAPE);
        let layout = CanvasLayout::new(
            &RecordingDraw::new(w, h).display,
            [640.0, 480.0],
            Anchor::Center,
        );
        // Drive the pointer to each button's drawn center: physical
        // center -> virtual through the inverse, then PointerEvents.
        for (item, expect_focus) in [(0usize, 0usize), (1, 1)] {
            let rect = main_items()[item].rect;
            let center_virtual = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
            let phys =
                layout.to_physical(Rect::new(center_virtual[0], center_virtual[1], 0.0, 0.0));
            let target = layout.to_virtual([phys.x, phys.y]);
            let dx = (target[0] - game.cursor.pos[0]).round() as i32;
            let dy = (target[1] - game.cursor.pos[1]).round() as i32;
            game.pointer_event(dx, dy, &layout);
            assert_eq!(game.main_focus.active, expect_focus, "{w}x{h} item {item}");
            assert!(game.main_focus.pointer);
        }
        // Click Quit, then Settings.
        game.pointer_event(0, -40, &layout);
        assert_eq!(game.main_focus.active, 0);
        game.key_event(K_MOUSE1);
        assert_eq!(
            game.stack.top(),
            Some(&Screen::Settings),
            "{w}x{h} click activates"
        );
    }
}

#[test]
fn name_field_edits_and_submits() {
    let mut game = Game::new();
    game.key_event(K_ESCAPE);
    game.key_event(K_ENTER);
    game.key_event(K_DOWN);
    game.key_event(K_DOWN);
    assert_eq!(game.settings_focus.active, 2);
    for ch in b"Fotonix" {
        game.key_event(*ch as i32 | 1024);
    }
    // Stock host backspace: key-down 127, then ctrl-h char event.
    game.key_event(K_BACKSPACE);
    assert_eq!(game.name.buf, b"Fotonix", "key-down half does not delete");
    game.key_event(8 | 1024);
    assert_eq!(game.name.buf, b"Fotoni", "one press, one character");
    game.key_event(K_HOME);
    game.key_event(K_END);
    // Ctrl-v char event requests the clipboard; the game pastes.
    game.key_event(22 | 1024);
    assert_eq!(game.name.buf, b"Fotonipasted");
    game.key_event(K_ENTER);
    assert!(
        game.log.contains(&"name Fotonipasted".to_string()),
        "{:?}",
        game.log
    );
    assert!(game.log.contains(&"clipboard read".to_string()));
}

#[test]
fn server_list_scrolls() {
    let mut game = Game::new();
    let rows: Vec<String> = (0..60).map(|i| format!("server {i}")).collect();
    let wheel = decode_stock(common::press(K_MWHEELDOWN)).unwrap();
    let reply = game.servers.step(rows.len(), wheel, None);
    assert_eq!(reply.action, Some(WidgetAction::Scroll(3)));
    let pgdn = decode_stock(common::press(K_PGDN)).unwrap();
    game.servers.step(rows.len(), pgdn, None);
    assert_eq!(game.servers.selected, 9);
    let end = decode_stock(common::press(K_END)).unwrap();
    game.servers.step(rows.len(), end, None);
    assert_eq!(game.servers.selected, 59);
    assert_eq!(game.servers.top, 50);
    // Click a drawn row: row_at over the drawn rect agrees.
    let rect = Rect::new(100.0, 100.0, 300.0, 160.0);
    let row = game
        .servers
        .row_at(rect, 16.0, rows.len(), [150.0, 100.0 + 16.0 * 3.0 + 1.0]);
    assert_eq!(row, Some(53));
    let reply = game
        .servers
        .step(rows.len(), UiInput::Press(ui::PointerButton::Primary), row);
    assert_eq!(reply.action, Some(WidgetAction::Select(53)));
    let drawn: Vec<&String> = game.servers.visible(rows.len()).map(|i| &rows[i]).collect();
    assert_eq!(drawn.len(), 10);
    assert_eq!(drawn[3], "server 53", "selected row is drawn where clicked");
}

#[test]
fn hud_anchors_in_one_frame() {
    let mut game = Game::new();
    let mut draw = RecordingDraw::new(1600, 900);
    game.session_frame(&mut draw);
    let pics = draw.pics();
    let first = pics.first().unwrap();
    if let Call::Pic { x, .. } = first {
        assert_eq!(*x, 0.0, "left element at physical 0");
    }
    let last = pics.last().unwrap();
    if let Call::Pic { x, w, .. } = last {
        assert!(
            (x + w - 1600.0).abs() <= 0.01,
            "right element ends at 1600: {} + {}",
            x,
            w
        );
    }
    // Crosshair: the 4x4 centered quad straddles physical 800.
    let crosshair = pics
        .iter()
        .find(|c| matches!(c, Call::Pic { w, h, .. } if *w < 10.0 && *h < 10.0));
    if let Some(Call::Pic { x, w, .. }) = crosshair {
        assert!(
            (x + w / 2.0 - 800.0).abs() <= 0.01,
            "crosshair centered at 800"
        );
    } else {
        panic!("no crosshair quad in {pics:?}");
    }
    // Colored name with shadow drew glyph quads.
    assert!(pics.len() > 10);
}

#[test]
fn shell_state_survives_session() {
    let mut game = Game::new();
    game.key_event(K_ESCAPE);
    game.key_event(K_ENTER);
    game.key_event(K_DOWN);
    game.key_event(K_DOWN);
    for ch in b"Ryan" {
        game.key_event(*ch as i32 | 1024);
    }
    let stack = game.stack.screens().to_vec();
    let focus = game.settings_focus;
    let buf = game.name.buf.clone();
    // Session begin/end: HUD frames draw, shell state untouched.
    let mut draw = RecordingDraw::new(1600, 900);
    game.session_frame(&mut draw);
    game.session_frame(&mut draw);
    assert_eq!(game.stack.screens(), stack.as_slice());
    assert_eq!(game.settings_focus, focus);
    assert_eq!(game.name.buf, buf);
}

#[test]
fn crate_makes_no_host_calls() {
    // Every log entry comes from the game's own handlers; drawing and
    // stepping without a game-visible action add nothing.
    let mut game = Game::new();
    game.key_event(K_ESCAPE);
    let mut draw = RecordingDraw::new(1280, 720);
    let before = game.log.clone();
    for _ in 0..10 {
        game.shell_frame(&mut draw);
        game.session_frame(&mut draw);
    }
    assert_eq!(game.log, before, "drawing made no host calls");
    // An unhandled key produces no log either.
    game.key_event(b'z' as i32);
    assert_eq!(game.log, before);
}
