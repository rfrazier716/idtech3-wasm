//! M6.4 cgame host domain state and screen orchestration.
//!
//! C spec: cl_cgame.c (lifecycle, first snapshot, cgame time,
//! snapshot/usercmd access) and cl_scrn.c SCR_DrawScreenField /
//! SCR_UpdateScreen order. VM ownership and trap dispatch are
//! runtime composition; renderer/UI/console/cinematic bodies stay
//! retained services with their named owners. This module decides
//! order and state, and returns ordered calls/effects as values.

use super::{ClientCore, Effect, Effects, SessionState, Snapshot, UserCmd};
use abi::EntityState;
use alloc::{format, vec::Vec};

pub const SNAPFLAG_NOT_ACTIVE: i32 = 2;
const CMD_BACKUP: i32 = 64;
const MAX_PARSE_ENTITIES: i32 = 8192;

/// Cgame guest lifecycle state (`cgvm` / `cls.cgameStarted`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CgameState {
    pub started: bool,
    pub mapname: Vec<u8>,
    /// Commands registered through CG_ADDCOMMAND, in order.
    pub commands: Vec<Vec<u8>>,
    /// SCR_UpdateScreen recursion depth (cl_scrn.c:559).
    pub screen_recursive: i32,
    pub screen_initialized: bool,
    pub cinematic: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StereoFrame {
    #[default]
    Center,
    Left,
    Right,
}

impl StereoFrame {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Center => 0,
            Self::Left => 1,
            Self::Right => 2,
        }
    }
}

/// Screen-field state, named for cl_scrn.c behavior. SessionState
/// carries most of it; cinematic is a screen-only state in C
/// (CA_CINEMATIC) with no session meaning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenState {
    Cinematic,
    Disconnected,
    Connecting,
    Challenging,
    Connected,
    Loading,
    Primed,
    Active,
}

/// Host facts SCR_DrawScreenField reads: UI presence/fullscreen,
/// video size for the wide-aspect clear, stereo mode, demo
/// recording for the overlay. Plain values, never service pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenFacts {
    pub ui_present: bool,
    pub ui_fullscreen: bool,
    pub vid_width: i32,
    pub vid_height: i32,
    pub stereo_enabled: bool,
    pub anaglyph: bool,
    pub demo_recording: bool,
    pub voip_meter: bool,
}

impl Default for ScreenFacts {
    fn default() -> Self {
        Self {
            ui_present: true,
            ui_fullscreen: false,
            vid_width: 640,
            vid_height: 480,
            stereo_enabled: false,
            anaglyph: false,
            demo_recording: false,
            voip_meter: false,
        }
    }
}

/// One ordered screen call. The host performs these in sequence;
/// trap-order tests compare this list exactly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenCall {
    BeginFrame(StereoFrame),
    UiIsFullscreen,
    WideAspectClear,
    DrawCinematic,
    StopAllSounds,
    UiSetActiveMenuMain,
    UiRefresh,
    UiDrawConnectScreen { loading: bool },
    CgameDrawActiveFrame(StereoFrame),
    DrawDemoRecording,
    DrawVoipMeter,
    ConsoleDraw,
    DrawDebugGraph,
    EndFrame,
}

impl ClientCore {
    pub fn screen_state(&self) -> ScreenState {
        if self.cgame.cinematic {
            return ScreenState::Cinematic;
        }
        match self.state {
            SessionState::Disconnected => ScreenState::Disconnected,
            SessionState::Connecting => ScreenState::Connecting,
            SessionState::Challenging => ScreenState::Challenging,
            SessionState::Connected => ScreenState::Connected,
            SessionState::Loading => ScreenState::Loading,
            SessionState::Primed => ScreenState::Primed,
            SessionState::Active | SessionState::Demo => ScreenState::Active,
        }
    }

    /// CL_InitCGame state leg (cl_cgame.c:808): mapname from
    /// CS_SERVERINFO, state CA_LOADING for CG_INIT, then CA_PRIMED.
    /// The host performs VM_Create/CG_INIT between the two states;
    /// `begin_cgame_init` returns the CG_INIT arguments
    /// (serverMessageSequence, lastExecutedServerCommand, clientNum)
    /// in C order. Console close / cheat reset / EndRegistration
    /// are retained-service effects the host orders around the call.
    pub fn begin_cgame_init(&mut self) -> (i32, i32, i32) {
        let info = self.configstrings.first().cloned().unwrap_or_default();
        let map = netcode::info::value(&info, b"mapname").to_vec();
        let mut mapname = b"maps/".to_vec();
        mapname.extend_from_slice(&map);
        mapname.extend_from_slice(b".bsp");
        self.cgame.mapname = mapname;
        self.state = SessionState::Loading;
        (
            self.server_message_sequence,
            self.last_executed_server_command,
            self.client_num,
        )
    }

    pub fn finish_cgame_init(&mut self) {
        self.cgame.started = true;
        self.state = SessionState::Primed;
    }

    /// CL_ShutdownCGame state leg (cl_cgame.c:470): catcher bit
    /// cleared and started flag dropped before CG_SHUTDOWN; safe
    /// with no guest. Returns whether a guest call is owed.
    pub fn shutdown_cgame_state(&mut self) -> bool {
        self.input.catcher &= !super::KEYCATCH_CGAME;
        self.cgame.started = false;
        self.cgame.commands.clear();
        true
    }

    /// CL_FirstSnapshot (cl_cgame.c:1000). NOT_ACTIVE snapshots do
    /// not activate. Active-action text returns as a console effect
    /// for the 8.1 command buffer and is cleared, in C order.
    /// Mumble/VoIP init remains 8.3.
    pub fn first_snapshot(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        if self.snap.snap_flags & SNAPFLAG_NOT_ACTIVE != 0 {
            return Self::done(effects);
        }
        self.state = SessionState::Active;
        self.first_snapshot_timing(now_ms);
        self.timedemo.base_time_ms = self.snap.summary.server_time_ms;
        if !self.settings.active_action.is_empty() {
            effects.push(Effect::Console {
                line: core::mem::take(&mut self.settings.active_action),
                developer: false,
            });
        }
        Self::done(effects)
    }

    /// CL_SetCGameTime (cl_cgame.c:1070), domain legs: primed ->
    /// first snapshot (demo first-frame skip), invalid-snap and
    /// backwards-snapshot errors with C wording, pause, freeze,
    /// timeNudge clamp, never-backwards, extrapolation mark, and
    /// adjust-on-new-snapshot. Demo message feeding and timedemo
    /// frame accounting stay with the host/demo state (M6.2/M6.5):
    /// the returned step tells the host whether cgame time is set.
    pub fn set_cgame_time(&mut self, now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        if self.state != SessionState::Active {
            if self.state != SessionState::Primed {
                return Self::done(effects);
            }
            if self.demo_playing && !self.first_demo_frame_skipped {
                self.first_demo_frame_skipped = true;
                return Self::done(effects);
            }
            if self.new_snapshots {
                self.new_snapshots = false;
                effects.extend(self.first_snapshot(now_ms).effects);
            }
            if self.state != SessionState::Active {
                return Self::done(effects);
            }
        }
        if !self.snap.summary.valid {
            effects.push(Effect::Error {
                code: 1,
                reason: b"CL_SetCGameTime: !cl.snap.valid".to_vec(),
            });
            return Self::done(effects);
        }
        if self.input.paused && self.settings.local_server {
            return Self::done(effects);
        }
        effects.extend(self.prediction_server_time(now_ms).effects);
        if self.demo_playing && self.settings.timedemo {
            // CL_SetCGameTime timedemo leg (cl_cgame.c:1164-1195):
            // deterministic serverTime samples; host feeds demo
            // records until snap is ahead (shim CL_Frame loop).
            self.server_time_ms = self.timedemo_frame(now_ms);
        }
        Self::done(effects)
    }

    /// CL_GetUserCmd (cl_cgame.c:146): future cmd is a drop error
    /// with C wording (note C prints ">=" for a ">" test; kept),
    /// overwritten cmd is a clean miss.
    pub fn get_usercmd(&self, cmd_number: i32) -> (Option<UserCmd>, Effects) {
        let mut effects = Vec::new();
        if cmd_number > self.cmd_number {
            effects.push(Effect::Error {
                code: 1,
                reason: format!("CL_GetUserCmd: {cmd_number} >= {}", self.cmd_number).into_bytes(),
            });
            return (None, Self::done(effects));
        }
        if cmd_number <= self.cmd_number - CMD_BACKUP {
            return (None, Self::done(effects));
        }
        (Some(self.cmd_at(cmd_number)), Self::done(effects))
    }

    pub fn current_cmd_number(&self) -> i32 {
        self.cmd_number
    }

    /// CL_GetParseEntityState (cl_cgame.c:175).
    pub fn get_parse_entity(&self, num: i32) -> (Option<EntityState>, Effects) {
        let mut effects = Vec::new();
        if num >= self.parse_entities_num {
            effects.push(Effect::Error {
                code: 1,
                reason: format!(
                    "CL_GetParseEntityState: {num} >= {}",
                    self.parse_entities_num
                )
                .into_bytes(),
            });
            return (None, Self::done(effects));
        }
        if num <= self.parse_entities_num - MAX_PARSE_ENTITIES {
            return (None, Self::done(effects));
        }
        let state = self
            .parse_entities
            .get((num & (MAX_PARSE_ENTITIES - 1)) as usize)
            .copied();
        (state, Self::done(effects))
    }

    /// CL_GetCurrentSnapshotNumber (cl_cgame.c:196).
    pub fn current_snapshot_number(&self) -> (i32, i32) {
        (
            self.snap.summary.message_num,
            self.snap.summary.server_time_ms,
        )
    }

    /// Snapshot access for prediction, with the M6.2 export leg.
    pub fn cgame_snapshot(&self, num: i32) -> (Option<Snapshot>, Effects) {
        self.get_snapshot(num)
    }

    /// CL_SetUserCmdValue (cl_cgame.c:259).
    pub fn set_usercmd_value(&mut self, weapon: i32, sensitivity: f32) {
        self.input.cgame_weapon = weapon;
        self.input.cgame_sensitivity = sensitivity;
    }

    /// CG_ADDCOMMAND / CG_REMOVECOMMAND registry. Command execution
    /// itself is the 8.1 console boundary; cgame claims through
    /// CG_CONSOLE_COMMAND in the host.
    pub fn add_cgame_command(&mut self, name: &[u8]) {
        if !self.cgame.commands.iter().any(|c| c == name) {
            self.cgame.commands.push(name.to_vec());
        }
    }
    pub fn remove_cgame_command(&mut self, name: &[u8]) {
        self.cgame.commands.retain(|c| c != name);
    }
    pub fn is_cgame_command(&self, name: &[u8]) -> bool {
        self.cgame.commands.iter().any(|c| c == name)
    }

    /// Tokenized argv the CG_ARGC/ARGV/ARGS traps read. Set by the
    /// host before CG_CONSOLE_COMMAND and server-command delivery,
    /// as C tokenizes into Cmd_Argv first.
    pub fn set_command_argv(&mut self, argv: Vec<Vec<u8>>) {
        self.command_argv = argv;
    }

    /// SCR_DrawScreenField order (cl_scrn.c:475) as values.
    pub fn draw_screen_field(&self, stereo: StereoFrame, facts: &ScreenFacts) -> Vec<ScreenCall> {
        let mut calls = alloc::vec![ScreenCall::BeginFrame(stereo)];
        if facts.ui_present {
            calls.push(ScreenCall::UiIsFullscreen);
        }
        let state = self.screen_state();
        let below_loading = matches!(
            state,
            ScreenState::Disconnected
                | ScreenState::Connecting
                | ScreenState::Challenging
                | ScreenState::Connected
        );
        if (facts.ui_fullscreen || below_loading) && facts.vid_width * 480 > facts.vid_height * 640
        {
            calls.push(ScreenCall::WideAspectClear);
        }
        if facts.ui_present && !facts.ui_fullscreen {
            match state {
                ScreenState::Cinematic => calls.push(ScreenCall::DrawCinematic),
                ScreenState::Disconnected => {
                    calls.push(ScreenCall::StopAllSounds);
                    calls.push(ScreenCall::UiSetActiveMenuMain);
                }
                ScreenState::Connecting | ScreenState::Challenging | ScreenState::Connected => {
                    calls.push(ScreenCall::UiRefresh);
                    calls.push(ScreenCall::UiDrawConnectScreen { loading: false });
                }
                ScreenState::Loading | ScreenState::Primed => {
                    calls.push(ScreenCall::CgameDrawActiveFrame(stereo));
                    calls.push(ScreenCall::UiRefresh);
                    calls.push(ScreenCall::UiDrawConnectScreen { loading: true });
                }
                ScreenState::Active => {
                    calls.push(ScreenCall::CgameDrawActiveFrame(stereo));
                    if facts.demo_recording {
                        calls.push(ScreenCall::DrawDemoRecording);
                    }
                    if facts.voip_meter {
                        calls.push(ScreenCall::DrawVoipMeter);
                    }
                }
            }
        }
        if self.input.catcher & super::KEYCATCH_UI != 0 && facts.ui_present {
            calls.push(ScreenCall::UiRefresh);
        }
        calls.push(ScreenCall::ConsoleDraw);
        if self.settings.debug_graph || self.settings.time_graph || self.settings.debug_move != 0 {
            calls.push(ScreenCall::DrawDebugGraph);
        }
        calls
    }

    /// SCR_UpdateScreen (cl_scrn.c:559): uninitialized is a no-op,
    /// recursion past two is a fatal error with C wording, stereo
    /// draws left then right, EndFrame last. No UI and not
    /// dedicated: no fields and no EndFrame, as C.
    ///
    /// When this returns a non-empty call list, `screen_recursive`
    /// stays elevated until the host calls [`Self::finish_update_screen`]
    /// after those calls complete (or unwind), so nested re-entry
    /// during `CgameDrawActiveFrame` or `UiRefresh` observes the
    /// active depth and faults past two.
    pub fn update_screen(&mut self, facts: &ScreenFacts) -> (Vec<ScreenCall>, Effects) {
        let mut effects = Vec::new();
        if !self.cgame.screen_initialized {
            return (Vec::new(), Self::done(effects));
        }
        self.cgame.screen_recursive += 1;
        if self.cgame.screen_recursive > 2 {
            self.cgame.screen_recursive = 0;
            effects.push(Effect::Error {
                code: 1,
                reason: b"SCR_UpdateScreen: recursively called".to_vec(),
            });
            return (Vec::new(), Self::done(effects));
        }
        let mut calls = Vec::new();
        if facts.ui_present {
            if facts.stereo_enabled || facts.anaglyph {
                calls.extend(self.draw_screen_field(StereoFrame::Left, facts));
                calls.extend(self.draw_screen_field(StereoFrame::Right, facts));
            } else {
                calls.extend(self.draw_screen_field(StereoFrame::Center, facts));
            }
            calls.push(ScreenCall::EndFrame);
        } else {
            // No screen calls returned; unwind depth immediately.
            self.cgame.screen_recursive = self.cgame.screen_recursive.saturating_sub(1);
        }
        (calls, Self::done(effects))
    }

    /// Complete one active `update_screen` frame, unwinding the
    /// recursion counter that [`Self::update_screen`] entered.
    pub fn finish_update_screen(&mut self) {
        if self.cgame.screen_recursive > 0 {
            self.cgame.screen_recursive -= 1;
        }
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::SessionState;

    fn active_core() -> ClientCore {
        let mut core = ClientCore::default();
        core.state = SessionState::Primed;
        core.snap.summary.valid = true;
        core.snap.summary.server_time_ms = 10_000;
        core.snap.summary.message_num = 3;
        core.new_snapshots = true;
        core
    }

    #[test]
    fn first_snapshot_and_cgame_time() {
        let mut core = active_core();
        core.settings.active_action = b"record demo1".to_vec();
        let e = core.set_cgame_time(9_900);
        assert_eq!(core.state, SessionState::Active);
        assert_eq!(core.prediction.server_time_delta, 100);
        assert!(core.settings.active_action.is_empty());
        assert!(
            e.effects
                .iter()
                .any(|x| matches!(x, Effect::Console { line, .. } if line == b"record demo1"))
        );
        // NOT_ACTIVE does not activate.
        let mut core = active_core();
        core.snap.snap_flags = SNAPFLAG_NOT_ACTIVE;
        core.set_cgame_time(9_900);
        assert_eq!(core.state, SessionState::Primed);
        // Demo first frame skipped once.
        let mut core = active_core();
        core.demo_playing = true;
        core.set_cgame_time(9_900);
        assert_eq!(core.state, SessionState::Primed);
        core.set_cgame_time(9_900);
        assert_eq!(core.state, SessionState::Active);
        // Invalid snap after activation is the C drop wording.
        core.snap.summary.valid = false;
        let e = core.set_cgame_time(9_950);
        assert!(e.effects.iter().any(|x| matches!(x,
            Effect::Error { code: 1, reason } if reason == b"CL_SetCGameTime: !cl.snap.valid")));
    }

    #[test]
    fn usercmd_and_parse_entity_bounds() {
        let mut core = ClientCore::default();
        core.cmd_number = 100;
        let (cmd, e) = core.get_usercmd(101);
        assert!(cmd.is_none());
        assert!(e.effects.iter().any(|x| matches!(x,
            Effect::Error { code: 1, reason } if reason == b"CL_GetUserCmd: 101 >= 100")));
        assert!(core.get_usercmd(36).0.is_none());
        assert!(core.get_usercmd(100).0.is_some());
        core.parse_entities_num = 10;
        core.parse_entities = alloc::vec![[abi::Word::default(); 52]; 8192];
        assert!(core.get_parse_entity(9).0.is_some());
        let (_, e) = core.get_parse_entity(10);
        assert!(e.effects.iter().any(|x| matches!(x,
            Effect::Error { code: 1, reason } if reason == b"CL_GetParseEntityState: 10 >= 10")));
    }

    #[test]
    fn screen_field_order_by_state() {
        let facts = ScreenFacts::default();
        let mut core = ClientCore::default();
        core.cgame.screen_initialized = true;
        let (calls, _) = core.update_screen(&facts);
        assert_eq!(core.cgame.screen_recursive, 1);
        core.finish_update_screen();
        assert_eq!(core.cgame.screen_recursive, 0);
        assert_eq!(
            calls,
            alloc::vec![
                ScreenCall::BeginFrame(StereoFrame::Center),
                ScreenCall::UiIsFullscreen,
                ScreenCall::StopAllSounds,
                ScreenCall::UiSetActiveMenuMain,
                ScreenCall::ConsoleDraw,
                ScreenCall::EndFrame,
            ]
        );
        core.state = SessionState::Active;
        let facts = ScreenFacts {
            demo_recording: true,
            ..facts
        };
        let (calls, _) = core.update_screen(&facts);
        core.finish_update_screen();
        assert_eq!(
            calls,
            alloc::vec![
                ScreenCall::BeginFrame(StereoFrame::Center),
                ScreenCall::UiIsFullscreen,
                ScreenCall::CgameDrawActiveFrame(StereoFrame::Center),
                ScreenCall::DrawDemoRecording,
                ScreenCall::ConsoleDraw,
                ScreenCall::EndFrame,
            ]
        );
        // Loading: cgame first, then connect screen over it.
        core.state = SessionState::Loading;
        let calls = core.draw_screen_field(StereoFrame::Center, &ScreenFacts::default());
        let pos = |c: ScreenCall| calls.iter().position(|x| *x == c).unwrap();
        assert!(
            pos(ScreenCall::CgameDrawActiveFrame(StereoFrame::Center))
                < pos(ScreenCall::UiDrawConnectScreen { loading: true })
        );
        // Uninitialized screen is a no-op and does not bump depth.
        core.cgame.screen_initialized = false;
        assert!(core.update_screen(&facts).0.is_empty());
        assert_eq!(core.cgame.screen_recursive, 0);
        // Real nested re-entry: depth 1 and 2 succeed; depth 3 errors
        // with C wording and resets depth to 0.
        core.cgame.screen_initialized = true;
        let (outer, e1) = core.update_screen(&facts);
        assert!(!outer.is_empty());
        assert!(e1.effects.is_empty());
        assert_eq!(core.cgame.screen_recursive, 1);
        let (nested, e2) = core.update_screen(&facts);
        assert!(!nested.is_empty());
        assert!(e2.effects.is_empty());
        assert_eq!(core.cgame.screen_recursive, 2);
        let (third, e3) = core.update_screen(&facts);
        assert!(third.is_empty());
        assert_eq!(core.cgame.screen_recursive, 0);
        assert!(e3.effects.iter().any(|x| matches!(x,
            Effect::Error { code: 1, reason } if reason == b"SCR_UpdateScreen: recursively called")));
    }

    #[test]
    fn cgame_lifecycle_state() {
        let mut core = ClientCore::default();
        core.configstrings = alloc::vec![Vec::new(); 1024];
        core.configstrings[0] = br"\mapname\aggressor".to_vec();
        core.server_message_sequence = 7;
        core.last_executed_server_command = 5;
        core.client_num = 2;
        assert_eq!(core.begin_cgame_init(), (7, 5, 2));
        assert_eq!(core.cgame.mapname, b"maps/aggressor.bsp");
        assert_eq!(core.state, SessionState::Loading);
        core.finish_cgame_init();
        assert!(core.cgame.started);
        assert_eq!(core.state, SessionState::Primed);
        core.input.catcher = super::super::KEYCATCH_CGAME | super::super::KEYCATCH_CONSOLE;
        core.add_cgame_command(b"scores");
        assert!(core.is_cgame_command(b"scores"));
        assert!(core.shutdown_cgame_state());
        assert!(!core.cgame.started);
        assert_eq!(core.input.catcher, super::super::KEYCATCH_CONSOLE);
        assert!(!core.is_cgame_command(b"scores"));
    }
}
