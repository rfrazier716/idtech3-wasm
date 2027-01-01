//! 2D presentation mechanism over game-owned state: a virtual canvas,
//! formatted text, and widget steppers that return typed actions.
//!
//! This is an SDK crate (rust/README.md, "Engine and SDK"). It owns
//! nothing and runs only when a game calls it; a game with bespoke or
//! minimal 2D (push-cube drawing one title picture through
//! `contracts::Draw2d`) never names it, and the engine does not know it
//! exists. It runs on the client side, in the shell and in the session
//! HUD alike, since both phase views lend a `Draw2d`.
//!
//! **Canvas** ([`canvas`]): [`CanvasLayout`] maps a virtual space the
//! game picks (640x480, 1280x720) onto the physical display read from
//! `Draw2d::display()` under an [`Anchor`]: `Stretch` is stock cgame's
//! `CG_AdjustFrom640`, `Center` is stock q3_ui's `UI_AdjustFrom640`
//! with its widescreen bias, and `Left`/`Right` pin the virtual space
//! to one side. The same layout answers the inverse,
//! [`CanvasLayout::to_virtual`], and the virtual rectangle the whole
//! display covers, [`CanvasLayout::visible`], which is the one clamp
//! the pointer cursor ([`PointerCursor`]) and hit testing share: a
//! cursor and a hit test can never disagree about where the screen
//! edge is (#132). [`Canvas`] borrows the game's `Draw2d` for one
//! frame and draws filled and outlined rectangles, pictures and bars.
//!
//! **Text** ([`text`]): glyphs come from a [`Glyphs`] source: the
//! stock 16x16 sprite-sheet charset ([`GridFont`]), a registered
//! `contracts::Font` ([`MetricFont`]), or the game's own table. Quake
//! color escapes are parsed with the stock `Q_IsColorString` rule and
//! looked up in a [`Palette`] (the stock `g_color_table` or the
//! game's); drop shadows, alignment, truncation by characters or width,
//! and measurement are in [`TextStyle`] and [`measure_text`].
//!
//! **Widgets** ([`input`], [`focus`], [`widget`], [`field`], [`list`],
//! [`screens`]): immediate-mode steppers over small state the game
//! stores ([`FocusState`], [`TextFieldState`], [`ListState`],
//! [`ScreenStack`]). Stock key numbers from `contracts::KeyEvent` are
//! decoded once into [`UiInput`] ([`input::decode_stock`], or the
//! game's own mapping); every stepper takes a `UiInput` and answers a
//! [`Reply`]: an optional [`WidgetAction`] and a [`Feedback`] hint
//! standing in for the stock move/buzz sounds.
//!
//! What it refuses to decide, because it is game policy or the host's:
//! no `.menu` script parser, preprocessor, string pool or `ownerDraw`
//! dispatch (`ui_shared.c` is not ported); no cvars, settings
//! persistence, server browsing, key binding tables or HUD content; it
//! never calls `Input::set_catcher`, `Input::set_cursor_mode`,
//! `Commands::queue` or `Sound::start_local_sound`: widgets return
//! actions and the game makes every host transition and plays every
//! sound. No retained scene graph, layout engine or styling language.
//!
//! Deterministic: `no_std` plus `alloc`, no statics, no clocks or
//! randomness; blinking and pulsing are the game's, driven from its own
//! time. Client-only, but a recorded input stream replays to the same
//! draw calls and actions.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod canvas;
pub mod cursor;
pub mod field;
pub mod focus;
pub mod input;
pub mod list;
pub mod screens;
pub mod text;
pub mod widget;

pub use canvas::{Anchor, BarFill, Canvas, CanvasLayout, Rect};
pub use contracts::{DisplayConfig, Draw2d, KeyEvent, PointerEvent, ShaderHandle};
pub use cursor::PointerCursor;
pub use field::{CharFilter, TextFieldState};
pub use focus::{FocusItem, FocusState, hit_test};
pub use input::{Modifiers, Nav, PointerButton, UiInput, decode_stock};
pub use list::ListState;
pub use screens::{ScreenStack, StackChange};
pub use text::{
    Align, ColorSpans, Escapes, GlyphQuad, Glyphs, GridFont, MetricFont, Palette, Shadow, Span,
    TextStyle, Truncate, color_spans, measure_text,
};
pub use widget::{
    Feedback, Reply, SliderSpec, WidgetAction, step_button, step_cycle, step_slider, step_toggle,
};
