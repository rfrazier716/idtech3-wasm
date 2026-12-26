//! Minimal UI guest scaffold in Rust: the M4 bindings proof.
//!
//! This is not a menu system. It exists to prove the generated UI
//! trap bindings (`ui_traps.rs`) compile into a guest, link against
//! the generated UI syscall table, and answer the engine's UI export
//! commands safely: `UI_GETAPIVERSION` returns 6 (`UI_API_VERSION`
//! in ui_public.h), init/shutdown are accepted, refresh and connect
//! screen draw nothing, console commands are declined, and unknown
//! commands print and return -1 instead of faulting. A real UI guest
//! grows from here; until then this module is built and driven
//! natively by `guest/check/check.py` and is deliberately not
//! packaged into the push-cube pk3, where it would replace the
//! engine's menu UI with a blank screen.
//!
//! Trap numbering note: the UI family puts trap_Error at 0 and
//! trap_Print at 1, swapped relative to game/cgame. The generated
//! bindings carry that; the native check's UI sink does too.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;

#[path = "../../../harness/checks/qvm-traps/generated/ui_traps.rs"]
mod traps;

qvm_runtime::arena_allocator!(128 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Ui);

// uiExport_t (ui_public.h)
const UI_GETAPIVERSION: i32 = 0;
const UI_INIT: i32 = 1;
const UI_SHUTDOWN: i32 = 2;
const UI_KEY_EVENT: i32 = 3;
const UI_MOUSE_EVENT: i32 = 4;
const UI_REFRESH: i32 = 5;
const UI_IS_FULLSCREEN: i32 = 6;
const UI_SET_ACTIVE_MENU: i32 = 7;
const UI_CONSOLE_COMMAND: i32 = 8;
const UI_DRAW_CONNECT_SCREEN: i32 = 9;
const UI_HASUNIQUECDKEY: i32 = 10;

const UI_API_VERSION: i32 = 6;

#[derive(Default)]
struct Ui {
    initialized: bool,
    active_menu: i32,
}

impl Ui {
    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            UI_GETAPIVERSION => UI_API_VERSION,
            UI_INIT => {
                self.initialized = true;
                print("pushcube ui: initialized\n");
                0
            }
            UI_SHUTDOWN => {
                self.initialized = false;
                0
            }
            UI_KEY_EVENT | UI_MOUSE_EVENT => 0,
            // Draw nothing: the scaffold has no menu to refresh and
            // no connect screen of its own.
            UI_REFRESH | UI_DRAW_CONNECT_SCREEN => 0,
            UI_IS_FULLSCREEN => 0,
            UI_SET_ACTIVE_MENU => {
                self.active_menu = args[1];
                0
            }
            // qfalse: not a command we recognize.
            UI_CONSOLE_COMMAND => 0,
            UI_HASUNIQUECDKEY => 0,
            command => {
                let mut line =
                    String::from("pushcube ui: unknown vmMain command ");
                push_i32(&mut line, command);
                line.push('\n');
                print(&line);
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| { slot.write(Ui::default()); },
        |ui: &mut Ui, args| ui.handle(args),
        // A nested activation cannot see state; the API version
        // answer does not need it, everything else is declined.
        |args| if args[0] == UI_GETAPIVERSION {
            UI_API_VERSION
        } else {
            -1
        },
    )
});

fn print(text: &str) {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

/// Integer formatting without core::fmt, as in the other guests.
fn push_i32(out: &mut String, value: i32) {
    let mut buf = [0u8; 12];
    let mut n = (value as i64).unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}
