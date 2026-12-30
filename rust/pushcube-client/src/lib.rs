//! Push-cube, client side: the native proof game of the SDK layer
//! campaign (#127, slice S4 #203), written fresh against
//! `contracts` only. Behavior reference is the QVM example
//! (`examples/push-cube`, `guest/pushcube-cgame`): snapshot
//! interpolation, naive own-player prediction, scene submission,
//! a small HUD. There is no QVM ui module to port; the shell is
//! the smallest honest one the lifecycle proof needs (below).
//!
//! One application-lifetime `ClientGame` (verdict V1, #127): the
//! shell phase and the session phase are states of this one
//! object, not separate slots. Boot lands in the shell; an input
//! action there (Enter) asks the host for a session; disconnect
//! or Escape in session returns to the shell with shell state
//! preserved and session state discarded. That transition, done
//! natively, is half of what S4 proves.
//!
//! Capability contexts the fill exercises (the contracts mark
//! them `Caller: proof`):
//!
//! - `snapshots` (session only): `current` for interpolation,
//!   `usercmd` history for prediction.
//! - `assets`: `load_world`, `register_model`, `register_shader`.
//! - `scene`: `clear`, `add_entity`, `render`.
//! - `draw2d`: `set_color`, `draw_pic`, `display` for the HUD
//!   and the shell's one screen.
//! - `input`: `is_down`, `set_catcher`, `set_cursor_mode` at the
//!   shell/session transitions.
//! - `commands`: `queue` for the connect/disconnect requests,
//!   `send_to_server` if the fill needs a reliable client command.
//! - `cvars`: `integer`; `log`: `print`.
//!
//! `sound`, `vfs` and `clock` have no proof caller; the fill does
//! not call them just to touch them.
//!
//! Scaffold (#203): entry points compile, track the phase, and
//! record the player's shell/session intent, but draw nothing and
//! request nothing from the host yet. Every stub is marked
//! `S4 fill:`; nothing here is gameplay.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;

use contracts::{
    ClientCtx, ClientGame, ClientQuery, GameFault, KeyEvent, Menu, PointerEvent, SessionBeginInfo,
    SessionCtx, SessionEndInfo, SessionFrame, ShellCtx, ShellFrame, ShellOutcome, ShellRequest,
};

/// Stock key numbers (`engine/code/client/keycodes.h`), the same
/// numbers `KeyEvent::key` carries.
const K_ENTER: i32 = 13;
const K_ESCAPE: i32 = 27;

/// Which phase the one client game is in. Shell state lives on
/// [`PushCubeClient`] across sessions; session state does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Shell,
    Session,
}

/// What the player asked for that the host has not been told yet.
/// The fill turns these into queued console commands
/// (`commands().queue`); recording intent first keeps the
/// scaffold honest about not requesting anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    /// Enter pressed in the shell: start a session.
    EnterSession,
    /// Escape pressed in session: leave to the shell.
    LeaveSession,
}

/// Session-only state, built at `session_begin` and discarded at
/// `session_end`. Prediction and snapshot history land here;
/// `client_num` is read by the fill's prediction.
#[derive(Clone, Copy, Debug, Default)]
struct Session {
    #[allow(dead_code)]
    client_num: i32,
    /// Snapshots the session frame has read (fill: interpolation
    /// and prediction state replaces this counter).
    snapshots_seen: u32,
}

/// The client game. Constructed once for the application lifetime
/// through [`new`], the non-capturing constructor composition
/// registers.
#[derive(Debug, Default)]
pub struct PushCubeClient {
    phase: Phase,
    /// Shell state, preserved across sessions: how many times the
    /// shell has been entered (boot counts once the fill draws).
    shell_entries: u32,
    intent: Option<Intent>,
    session: Option<Session>,
}

/// The intent a key transition records in `phase`, if any:
/// Enter in the shell enters a session, Escape in session leaves
/// it. Key releases and every other key record nothing.
fn intent_for(phase: Phase, event: KeyEvent) -> Option<Intent> {
    match (phase, event.key, event.down) {
        (Phase::Shell, K_ENTER, true) => Some(Intent::EnterSession),
        (Phase::Session, K_ESCAPE, true) => Some(Intent::LeaveSession),
        _ => None,
    }
}

/// The constructor `pushcube-app` registers as
/// `contracts::ClientConstructor`.
pub fn new() -> Box<dyn ClientGame> {
    Box::new(PushCubeClient::default())
}

impl ClientGame for PushCubeClient {
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.phase = Phase::Shell;
        self.shell_entries += 1;
        // S4 fill: register the shell's shader and draw the
        // minimal shell (one screen: title, "press Enter") from
        // shell_frame; set the cursor visible and the key catcher
        // to the shell.
        ctx.client()
            .log()
            .print(b"pushcube client: shell (scaffold)\n");
        Ok(())
    }

    fn shell_frame(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        // S4 fill: draw the shell screen, or loading progress
        // while frame.loading is set; act on a recorded
        // EnterSession intent by queueing the session request.
        // The shell covers the screen even while it draws nothing
        // yet, so key routing matches the finished shape.
        Ok(ShellOutcome { fullscreen: true })
    }

    fn session_begin(
        &mut self,
        _ctx: &mut SessionCtx<'_>,
        info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        self.phase = Phase::Session;
        self.intent = None;
        self.session = Some(Session {
            client_num: info.client_num,
            snapshots_seen: 0,
        });
        // S4 fill: assets().load_world, register the player models
        // and HUD shader, lock the pointer (input().set_cursor_mode
        // and set_catcher).
        Ok(())
    }

    fn session_frame(
        &mut self,
        _ctx: &mut SessionCtx<'_>,
        _frame: SessionFrame,
    ) -> Result<(), GameFault> {
        if let Some(session) = &mut self.session {
            session.snapshots_seen += 1;
        }
        // S4 fill: read snapshots().current(), interpolate the
        // cube, predict the own player from usercmd history,
        // submit the scene (clear/add_entity/render) and the HUD
        // (draw2d); act on a LeaveSession intent.
        Ok(())
    }

    fn session_end(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        _info: SessionEndInfo,
    ) -> Result<(), GameFault> {
        // Shell state (shell_entries) is preserved; session state
        // is discarded whole, as the contract requires.
        self.phase = Phase::Shell;
        self.session = None;
        self.intent = None;
        self.shell_entries += 1;
        // S4 fill: visible cursor and shell key catcher again.
        Ok(())
    }

    fn key_event(&mut self, _ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault> {
        if let Some(intent) = intent_for(self.phase, event) {
            self.intent = Some(intent);
        }
        Ok(())
    }

    fn pointer_event(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _event: PointerEvent,
    ) -> Result<(), GameFault> {
        // S4 fill: accumulate view angles for prediction; the host
        // stamps usercmds from its own input state meanwhile.
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shell_request(
        &mut self,
        _ctx: &mut ShellCtx<'_>,
        request: ShellRequest,
    ) -> Result<(), GameFault> {
        // The host asks for a menu (disconnect, escape, match end).
        // The minimal shell has one screen; Main and InGame both
        // land on it, None leaves the session view alone.
        let ShellRequest::SetActiveMenu(menu) = request;
        if menu != Menu::None && self.phase == Phase::Session {
            self.intent = Some(Intent::LeaveSession);
        }
        Ok(())
    }

    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.session = None;
        self.intent = None;
        Ok(())
    }

    fn query(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _query: ClientQuery,
    ) -> Result<Option<i32>, GameFault> {
        // No crosshair player, attacker, or event handling to
        // report: push-cube has no combat.
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn enter_in_shell_and_escape_in_session_record_intent() {
        let key = |key, down| KeyEvent {
            key,
            down,
            time_ms: 0,
        };
        assert_eq!(
            intent_for(Phase::Shell, key(K_ENTER, true)),
            Some(Intent::EnterSession)
        );
        assert_eq!(
            intent_for(Phase::Session, key(K_ESCAPE, true)),
            Some(Intent::LeaveSession)
        );
        // Releases, the wrong phase, and other keys record nothing.
        assert_eq!(intent_for(Phase::Shell, key(K_ENTER, false)), None);
        assert_eq!(intent_for(Phase::Session, key(K_ENTER, true)), None);
        assert_eq!(intent_for(Phase::Shell, key(K_ESCAPE, true)), None);
        assert_eq!(intent_for(Phase::Shell, key(32, true)), None);
    }
}
