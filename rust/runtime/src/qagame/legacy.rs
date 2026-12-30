//! The adapter-only legacy capability set: what qagame needs that no
//! native game gets, built on the core mechanism in
//! `engine::server::ServerState` (its `legacy` methods). Only this
//! adapter reaches it, by downcasting `ServerCtx::legacy`; a game-tier
//! crate cannot name `ServerState`, so it cannot.
//!
//! Scaffold (S2): the reach is real; every other body is S2 fill.

use alloc::string::String;

use contracts::{GameFault, ServerCtx};
use engine::server::ServerState;

use crate::server_host::Trap;

/// The legacy set for one trap, borrowed from the context.
pub struct LegacySet<'a> {
    #[allow(dead_code)] // S2 fill: every method below reads it
    state: &'a mut ServerState,
}

impl<'a> LegacySet<'a> {
    /// Reaches the legacy set. A host without legacy support (or one
    /// whose state is not the typed host's) is a fatal composition
    /// error: the adapter cannot run without it.
    pub fn reach(ctx: &'a mut ServerCtx<'_>) -> Result<Self, GameFault> {
        ctx.legacy()
            .and_then(|any| any.downcast_mut::<ServerState>())
            .map(|state| LegacySet { state })
            .ok_or_else(|| GameFault::Fatal(String::from("qagame adapter: host has no legacy set")))
    }

    /// A `BOTLIB_*` trap, whole, to the botlib instance (bots crate).
    /// Client commands botlib captures run nested in the adapter after
    /// this returns, as `BotTrapAnswer::client_commands` does today.
    pub fn botlib(&mut self, _trap: &Trap, _guest: &mut [u8]) -> Result<i32, GameFault> {
        todo!(
            "S2 fill: Engine::bot_trap's dispatch, with botlib setup/load-map/shutdown at C's points"
        )
    }

    /// `BOTLIB_GET_SNAPSHOT_ENTITY`: the bot seat's `index`th snapshot
    /// entity, or -1.
    pub fn snapshot_entity(&mut self, _seat: contracts::Seat, _index: i32) -> i32 {
        todo!("S2 fill: traps.rs BOTLIB_GET_SNAPSHOT_ENTITY")
    }

    /// `BOTLIB_GET_CONSOLE_MESSAGE`: the bot seat's next reliable
    /// command text, if any.
    pub fn console_message(&mut self, _seat: contracts::Seat) -> Option<alloc::vec::Vec<u8>> {
        todo!("S2 fill: traps.rs BOTLIB_GET_CONSOLE_MESSAGE")
    }

    /// `G_FS_FOPEN_FILE` in write/append mode and `G_FS_WRITE` on its
    /// handle (`g_log`); the contract `vfs` is read only.
    pub fn open_write(&mut self, _path: &[u8], _append: bool) -> Option<i32> {
        todo!("S2 fill: Engine::fs_open_write")
    }

    pub fn write(&mut self, _handle: i32, _bytes: &[u8]) -> usize {
        todo!("S2 fill: Engine::fs_write")
    }

    pub fn close_write(&mut self, _handle: i32) {
        todo!("S2 fill: Engine::fs_close")
    }

    /// `G_DEBUG_POLYGON_CREATE` / `_DELETE` (botlib debug drawing).
    pub fn debug_polygon_create(&mut self, _color: i32, _points: &[[f32; 3]]) -> i32 {
        todo!("S2 fill: Engine::bot_debug_polygon_create")
    }

    pub fn debug_polygon_delete(&mut self, _id: i32) {
        todo!("S2 fill: Engine::bot_debug_polygon_delete")
    }

    /// The core mechanism (drops, bot usercmds, exec position, guest
    /// world view, host writes) the adapter calls directly.
    pub fn state(&mut self) -> &mut ServerState {
        self.state
    }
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
        assert!(LegacySet::reach(&mut ctx).is_ok());

        // A legacy slot that is not the typed host's state is refused.
        let mut other = NoLegacy;
        let mut ctx = ServerCtx::new(&mut other);
        assert!(matches!(
            LegacySet::reach(&mut ctx),
            Err(GameFault::Fatal(_))
        ));
    }
}
