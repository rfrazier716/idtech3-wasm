//! Read-only probe of composition state for end-to-end tests
//! (debug build only, `harness` feature). The test driver
//! reads it between manual steps to wait on observable facts
//! (menu up, map loaded, snapshot flowing, player position)
//! instead of sleeping on wall time or matching log lines.
//! It reads and never writes: probing does not change a run.

use alloc::format;
use alloc::string::String;

use runtime::client::SessionState;

use crate::composition::EngineComposition;
use runtime::render::gpu::Gpu;

fn state_name(state: SessionState) -> &'static str {
    match state {
        SessionState::Disconnected => "disconnected",
        SessionState::Challenging => "challenging",
        SessionState::Connecting => "connecting",
        SessionState::Connected => "connected",
        SessionState::Loading => "loading",
        SessionState::Primed => "primed",
        SessionState::Active => "active",
        SessionState::Demo => "demo",
    }
}

/// JSON string escape for the few free-text fields.
fn quoted(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    for &b in bytes {
        match b {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\u{b:04x}")),
        }
    }
    out.push('"');
    out
}

/// One JSON object; `steps` and `heap_bytes` come from the
/// wasm shell, which owns them.
pub fn probe<G: Gpu>(engine: &EngineComposition<G>, steps: u32, heap_bytes: u64) -> String {
    let packs = &crate::composition::client_services_ref::<G>(&engine.client_host).host;
    let core = &engine.client_host.state.core;
    let snap = &core.snap;
    let p = &snap.player;
    let f = |i: usize| p[i].as_f32();
    // Where the UI last drew its cursor, in canvas pixels
    // (null before the UI draws one).
    let cursor = match engine.instruments.borrow().ui_cursor {
        Some((x, y)) => format!("[{x},{y}]"),
        None => String::from("null"),
    };
    // playerState_t words: origin 5..8, weapon 36,
    // viewangles 38..41, pm_type 1, stats[STAT_HEALTH] 46,
    // ammo[MAX_WEAPONS] 94..110 (q_shared.h).
    let weapon = p[36].as_i32();
    let ammo = p[94 + weapon.clamp(0, 15) as usize].as_i32();
    format!(
        concat!(
            "{{\"steps\":{},\"heap_bytes\":{},\"packs\":{},",
            "\"pack_dir_bytes\":{},\"pack_open_bytes\":{},",
            "\"menu\":{},\"menu_failed\":{},\"server\":{},",
            "\"catcher\":{},\"cursor\":{},",
            "\"state\":\"{}\",\"map\":{},\"snap\":{{\"valid\":{},",
            "\"time\":{},\"num\":{},\"entities\":{}}},",
            "\"player\":{{\"client\":{},\"pm_type\":{},\"health\":{},",
            "\"weapon\":{},\"ammo\":{},",
            "\"origin\":[{},{},{}],\"angles\":[{},{},{}]}}}}"
        ),
        steps,
        heap_bytes,
        packs.pack_sources.len(),
        packs
            .pack_sources
            .values()
            .map(|source| source.pack.resident_bytes() as u64)
            .sum::<u64>(),
        packs.range.open_bytes(),
        engine.ui_menu_active,
        engine.ui_menu_failed,
        engine.server_running,
        core.input.catcher,
        cursor,
        state_name(core.state),
        quoted(&core.mapname),
        snap.summary.valid,
        snap.summary.server_time_ms,
        snap.summary.message_num,
        snap.entities.len(),
        core.client_num,
        p[1].as_i32(),
        p[46].as_i32(),
        weapon,
        ammo,
        f(5),
        f(6),
        f(7),
        f(38),
        f(39),
        f(40),
    )
}
