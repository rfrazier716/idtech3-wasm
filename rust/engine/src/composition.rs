//! What an app registers: one constructor per game side. Constructors
//! are non-capturing function pointers, so a registration carries no
//! state and the host decides when (and how often) a game is built:
//! once per server spawn, once per application for the client.

use contracts::{ClientConstructor, ServerConstructor};

/// The games an app composes the engine with.
#[derive(Clone, Copy, Debug)]
pub struct Composition {
    /// Builds the server game at each spawn: `runtime::qagame::new`
    /// for QVM games, a game crate's constructor for native ones.
    pub server: ServerConstructor,
    /// Builds the one application-lifetime client game:
    /// `runtime::client_game::new` for QVM games, a game crate's
    /// constructor for native ones. `None` registers no client
    /// game; the host console fallback answers instead (host
    /// behavior, not a third game slot). S3 scaffold: the product
    /// registers `None` until the fill cuts the client loop over.
    pub client: Option<ClientConstructor>,
}
