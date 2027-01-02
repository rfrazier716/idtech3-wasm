//! Sandbox composition: the app crate of the sandbox game.
//! Composition wiring only: it registers the two native
//! constructors with the engine and names the directory and packs
//! the game runs from. Everything else is the game crates' or the
//! host's.
//!
//! The web host depends on this crate optionally, behind its
//! `sandbox` cargo feature; the default product does not name it,
//! so deleting `sandbox/` leaves the engine and OpenArena building.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use engine::Composition;

/// The game directory the pack lives in, next to the host page.
pub const FS_GAME: &str = "sandbox";

/// Packs the game needs inside [`FS_GAME`], in load order. The one
/// pack carries everything the game uses: map, shaders, font.
pub const PACKS: &[&str] = &["pak0.pk3"];

// ANCHOR: composition
/// The composition a host registers to run the sandbox: both sides
/// native, each constructor non-capturing as the contracts require.
pub fn composition() -> Composition {
    Composition {
        name: "sandbox",
        server: Some(sandbox_server::new),
        client: Some(sandbox_client::new),
    }
}
// ANCHOR_END: composition

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_registers_both_native_sides() {
        let composition = composition();
        let _server = (composition.server.expect("server registered"))();
        let _client = (composition.client.expect("client registered"))();
    }
}
