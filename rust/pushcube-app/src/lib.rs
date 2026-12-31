//! Push-cube composition: the app crate of the native proof game
//! (#127, slice S4 #203). Composition wiring only, a few dozen
//! lines: it registers the two native constructors with the
//! engine and names the game directory and packs the game runs
//! from. Everything else is the game crates' or the host's.
//!
//! Host selection (fill decision, recorded on #203): the web
//! host depends on this crate optionally, behind its `push-cube`
//! cargo feature, and a build variant (`tools/build.sh
//! --push-cube`) composes it instead of the QVM OpenArena game.
//! The default product build does not name this crate at all, so
//! deletability leg (a) removes the game tier and this
//! composition and the product still builds. `engine::Composition`
//! still carries constructors only; the pack list and `fs_game`
//! live here as data the host reads, rather than growing
//! permanent core surface for one proof game.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use engine::Composition;

/// The game directory (`fs_game`): an overlay over the
/// OpenArena base assets, never bundled with the engine. The
/// native game ships no `.qvm` modules; the pack carries the map
/// only, and the base packs supply the charset, crosshair and
/// player models the client registers.
pub const FS_GAME: &str = "pushcube";

/// Packs the game needs inside [`FS_GAME`], in load order.
pub const PACKS: &[&str] = &["pak0.pk3"];

/// The composition a host registers to run native push-cube:
/// both sides native, each constructor non-capturing as the
/// contracts require.
pub fn composition() -> Composition {
    Composition {
        name: "pushcube",
        server: Some(pushcube_server::new),
        client: Some(pushcube_client::new),
    }
}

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
