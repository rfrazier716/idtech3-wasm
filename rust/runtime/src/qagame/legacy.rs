//! The adapter's reach into the legacy capability set: what qagame
//! needs that no native game gets (botlib, bot seats, the file handle
//! traps, `EXEC_NOW`/`EXEC_INSERT` console text, debug polygons, the
//! re-entrant drop/think/command mechanism, and scopes over the
//! guest's own memory), all on `engine::server::ServerState` and its
//! `Scope`'s legacy methods. Only this adapter reaches it, by
//! downcasting `ServerCtx::legacy`; a game-tier crate cannot name
//! `ServerState`, so it cannot.

use alloc::string::String;

use contracts::{GameFault, ServerCtx};
use engine::server::ServerState;

/// The typed host's state behind `ctx`, or `Fatal` when the host
/// lends no legacy set (a host that is not the typed server host).
pub fn reach<'a>(ctx: &'a mut ServerCtx<'_>) -> Result<&'a mut ServerState, GameFault> {
    ctx.legacy()
        .and_then(|any| any.downcast_mut::<ServerState>())
        .ok_or_else(|| GameFault::Fatal(String::from("qagame adapter: host has no legacy set")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::any::Any;

    struct NoLegacy;

    impl contracts::ServerCapabilities for NoLegacy {
        fn world(&mut self) -> &mut dyn contracts::World {
            unreachable!()
        }
        fn net(&mut self) -> &mut dyn contracts::Net {
            unreachable!()
        }
        fn cvars(&mut self) -> &mut dyn contracts::Cvars {
            unreachable!()
        }
        fn commands(&mut self) -> &mut dyn contracts::Commands {
            unreachable!()
        }
        fn vfs(&mut self) -> &mut dyn contracts::Vfs {
            unreachable!()
        }
        fn clock(&mut self) -> &mut dyn contracts::Clock {
            unreachable!()
        }
        fn log(&mut self) -> &mut dyn contracts::Log {
            unreachable!()
        }
        fn legacy(&mut self) -> Option<&mut dyn Any> {
            Some(self)
        }
    }

    #[test]
    fn reaches_the_typed_host_state_only() {
        let mut state = ServerState::new();
        let mut ctx = ServerCtx::new(&mut state);
        assert!(reach(&mut ctx).is_ok());

        // A legacy slot that is not the typed host's state is refused.
        let mut other = NoLegacy;
        let mut ctx = ServerCtx::new(&mut other);
        assert!(matches!(reach(&mut ctx), Err(GameFault::Fatal(_))));
    }
}
