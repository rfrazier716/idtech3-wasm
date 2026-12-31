//! What an app registers: one constructor per game side. Constructors
//! are non-capturing function pointers, so a registration carries no
//! state and the host decides when (and how often) a game is built:
//! once per server spawn.

use contracts::ServerConstructor;

/// The games an app composes the engine with. S3 adds the client side.
#[derive(Clone, Copy, Debug)]
pub struct Composition {
    /// Builds the server game at each spawn: `runtime::qagame::new`
    /// for QVM games, a game crate's constructor for native ones.
    pub server: ServerConstructor,
}
