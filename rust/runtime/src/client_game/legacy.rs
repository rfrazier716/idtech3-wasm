//! The adapter's reach into the client legacy capability set: what
//! cgame+ui need that no native game gets (immediate console
//! execution `EXEC_NOW` / `EXEC_INSERT`, nested screen refresh
//! `CG_UPDATESCREEN` / `UI_UPDATESCREEN`, the guest's map load, LAN
//! browsing, cinematics, the PC parser, clipboard, CD key, and
//! the file-handle traps), all on `engine::client::ClientState`
//! and its legacy methods. Only this adapter reaches it, by
//! downcasting `ClientCtx::legacy`; a game-tier crate cannot name
//! `ClientState`, so it cannot. Mirrors `qagame::legacy`
//! deliberately (S2 shape, same downcast discipline).

use alloc::string::String;

use contracts::{ClientCtx, GameFault};
use engine::client::ClientState;

/// The typed host's state behind `ctx`, or `Fatal` when the host
/// lends no legacy set (a host that is not the typed client host).
pub fn reach<'a>(ctx: &'a mut ClientCtx<'_>) -> Result<&'a mut ClientState, GameFault> {
    ctx.legacy()
        .and_then(|any| any.downcast_mut::<ClientState>())
        .ok_or_else(|| GameFault::Fatal(String::from("client adapter: host has no legacy set")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaches_the_typed_host_state_only() {
        let mut state = ClientState::new(
            client::ClientCore::new(client::ClientSettings::default()),
            alloc::boxed::Box::new(engine::client::NoTransport),
            alloc::boxed::Box::new(engine::client::NoServices),
            alloc::boxed::Box::new(engine::client::NoInput),
        );
        let mut ctx = ClientCtx::new(&mut state);
        assert!(reach(&mut ctx).is_ok());
    }
}
