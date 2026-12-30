//! Push-cube composition: the app crate of the native proof game
//! (#127, slice S4 #203). Composition wiring only, a few dozen
//! lines: it registers the two native constructors with the
//! engine and names the game directory and packs the game runs
//! from. Everything else is the game crates' or the host's.
//!
//! Scaffold (#203): nothing consumes this yet. The product still
//! composes the QVM OpenArena game in `host-web`, so behavior is
//! unchanged; the fill wires a host to [`composition`] (how the
//! host selects a game is a fill decision recorded on #203) and
//! makes [`FS_GAME`] and [`PACKS`] real. `engine::Composition`
//! carries constructors only today, so the pack list and
//! `fs_game` live here as data until composition grows fields
//! for them or the host reads them from the app crate directly.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use engine::Composition;

/// The game directory (`fs_game`), as the QVM example uses it:
/// an overlay over the base assets, never bundled with the engine.
pub const FS_GAME: &str = "pushcube";

/// Packs the game needs inside [`FS_GAME`], in load order. The
/// native game ships no `.qvm` modules; the pack carries the map
/// and whatever assets the fill registers. S4 fill: build this
/// pack from `examples/push-cube`'s map (or its successor) and
/// point the host's pack loading at it.
pub const PACKS: &[&str] = &["pak0.pk3"];

/// The composition a host registers to run native push-cube:
/// both sides native, each constructor non-capturing as the
/// contracts require.
pub fn composition() -> Composition {
    Composition {
        server: pushcube_server::new,
        client: Some(pushcube_client::new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_registers_both_native_sides() {
        let composition = composition();
        let _server = (composition.server)();
        let _client = (composition.client.expect("client registered"))();
    }
}
