//! What an app registers: one optional constructor per game side.
//! Both `None` is a legal composition: no game registered. Constructors
//! are non-capturing function pointers, so a registration carries no
//! state and the host decides when (and how often) a game is built:
//! once per server spawn, once per application for the client.

use contracts::{ClientConstructor, ServerConstructor};

/// The games an app composes the engine with.
#[derive(Clone, Copy, Debug)]
pub struct Composition {
    /// Builds the server game at each spawn: `runtime::qagame::new`
    /// for QVM games, a game crate's constructor for native ones.
    /// `None` registers no server game (S5, #213): a build with
    /// legacy QVM support off and no native game composed boots
    /// to "no game registered", and a spawn attempt faults with
    /// that message instead of entering a game.
    pub server: Option<ServerConstructor>,
    /// Builds the one application-lifetime client game:
    /// `runtime::client_game::new` for QVM games, a game crate's
    /// constructor for native ones. `None` registers no client
    /// game; the host console fallback answers instead (host
    /// behavior, not a third game slot). S3 scaffold: the product
    /// registers `None` until the fill cuts the client loop over.
    pub client: Option<ClientConstructor>,
}
