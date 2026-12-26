//! M6.5 frame/lifecycle domain state and ordered calls.
//!
//! C spec: common.c Com_Frame (event loop, SV_Frame, second event
//! loop, CL_Frame), cl_main.c CL_Init/CL_Shutdown/CL_Disconnect/
//! CL_MapLoading/CL_Vid_Restart_f/CL_Snd_Restart_f/CL_Frame.
//! Retained bodies stay with owners: UI/console/cinematic 8.1,
//! VoIP/Mumble 8.3, AVI 8.4, renderer/sound Phase 9. This module
//! decides order/state and returns calls as values; raising C work
//! rides runtime requests, no longjmp crosses Rust.

use super::{ClientCore, Effect, Effects, SessionState};
use alloc::{vec, vec::Vec};

/// One ordered lifecycle/retained call. Owner named per variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LifecycleCall {
    InitConsole,      // 8.1
    InitInput,        // Phase 9 platform
    InitRenderer,     // Phase 9
    InitUi,           // 8.1
    InitSound,        // Phase 9
    ShutdownCgame,    // guest lifecycle, runtime performs
    ShutdownUi,       // 8.1
    ShutdownRenderer, // Phase 9
    ShutdownSound,    // Phase 9
    ShutdownInput,    // Phase 9
    ShutdownConsole,  // 8.1
    DisableSounds,    // Phase 9
    StopAllSounds,    // Phase 9
    ClearSoundBuffer, // Phase 9
    StopCinematic,    // 8.1
    RunCinematic,     // 8.1, SCR_RunCinematic after audio/voice
    CloseAvi,         // 8.4
    VoiceCleanup,     // 8.3 Mumble unlink + VoIP codec teardown
    SetMainMenu,      // 8.1 UI_SET_ACTIVE_MENU UIMENU_MAIN
    SetNoMenu,        // 8.1 UIMENU_NONE
    /// CL_FlushMemory (cl_main.c:1273): clear client hunk memory and
    /// restart hunk users (renderer/sound/UI). Owner: Phase 9
    /// renderer/sound plus 8.1 UI; emitted by downloads-complete
    /// (cl_main.c:2154) and error-drop (common.c:332) domain paths.
    FlushMemory,
    LoadMap {
        mapname: Vec<u8>,
    },
    LocalServerStart {
        mapname: Vec<u8>,
    },
    LocalServerStop {
        reason: Vec<u8>,
    },
    /// CL_Vid_Restart_f non-early-return leg (cl_main.c:1944):
    /// raising request the shim performs; the ordered
    /// shutdown/init calls around it are the retained-service legs.
    /// Owner: Phase 9 renderer.
    RestartRenderer,
    /// CL_Snd_Restart_f (cl_main.c:2030): sound shutdown, then the
    /// vid restart that reinitializes it. Owner: Phase 9 sound.
    RestartSound,
    /// CL_Frame auto-record start (cl_main.c:3043-3073): the domain
    /// demo recorder owns start/stop and the file effects that
    /// follow this call; the host only performs those file effects.
    StartAutoRecordDemo {
        name: Vec<u8>,
    },
    /// CL_Frame auto-record stop (cl_main.c:3075-3078), same owner
    /// as `StartAutoRecordDemo`.
    StopAutoRecordDemo,
    UpdateScreen,
    /// CL_Disconnect head/tail retained primitives (cl_main.c:1393):
    /// fullscreen/download/demo-file close before packet leg;
    /// pure-pak clear, retained cl/clc wipe, sv_cheats/GUID/old-game
    /// after it. Domain owns order/state; shim performs primitives.
    DisconnectHead {
        show_main_menu: bool,
    },
    DisconnectTail {
        show_main_menu: bool,
    },
    /// CL_Shutdown tail retained primitives (cl_main.c:3783):
    /// command removal, cl_running/cls wipe, catcher. Performed once.
    ShutdownTail,
    /// Retained vid-restart primitive after FS conditional restart
    /// returns false (cl_main.c:1944-2028), excluding pre-legs and
    /// FS restart domain already ordered. Owner Phase 9/8.1 UI.
    VidRestartPrimitive,
    SndShutdownPrimitive,
    SetCvar {
        name: Vec<u8>,
        value: Vec<u8>,
    },
    /// FS_PureServerSetLoaded/ReferencedPaks (cl_parse.c:382-386).
    InstallPurePaks {
        loaded_sums: Vec<u8>,
        loaded_names: Vec<u8>,
        referenced_sums: Vec<u8>,
        referenced_names: Vec<u8>,
    },
    /// Deferred CL_InitDownloads after FS install/restart; host
    /// resumes with fresh FS_ComparePaks facts (cl_main.c:2344).
    /// Retained CL_SystemInfoChanged leg (cl_parse.c:343): systeminfo
    /// cvars applied to retained store (8.1) in C order; domain has
    /// already recorded server_id/cheat/pure/fs_game facts.
    SystemInfo {
        info: Vec<u8>,
        /// Capture cl_oldGame only on gamestate entry
        /// (cl_parse.c:539-543), not cs systeminfo updates.
        capture_old_game: bool,
    },
    /// Retained key mirror clear leg (E4.6): zero the
    /// mirror down/repeat copy in settle after the Rust
    /// owner cleared its state. Deletes with the mirror.
    ClearKeyStates,
    /// CG_KEY_SETCATCHER retained leg as ordered action, never a
    /// synchronous call under dispatch (Key_ClearStates re-enters
    /// CL_KeyEvent). Owner 8.1.
    SetKeyCatcher {
        catcher: i32,
    },
    /// CL_ParseSnapshot clears cl_paused->modified at entry,
    /// including invalid-delta snapshots (cl_parse.c:227).
    ClearPausedModified,
    InitDownloads,
    /// Deferred CL_NextDownload after download rename settles;
    /// host resumes with fresh checksum fact (cl_main.c:2244).
    NextDownload,
    ClearNextDemo,
    RunCommand {
        command: Vec<u8>,
        execute_now: bool,
    },
    AudioUpdate, // S_Update Phase 9
    VoiceFrame,  // CL_CaptureVoip + Mumble, 8.3
    ConsoleRun,  // Con_RunConsole 8.1
    AviFrame,    // CL_TakeVideoFrame 8.4
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lifecycle {
    pub running: bool,
    pub dedicated: bool,
    pub local_server_running: bool,
    pub frame_count: i32,
    pub frametime_ms: i32,
    pub real_frametime_ms: i32,
    pub ui_started: bool,
    pub renderer_started: bool,
    pub sound_started: bool,
    pub avi_recording: bool,
    pub shutdown_recursive: bool,
    pub server_frame_msec: i32,
}

impl ClientCore {
    /// CL_Init (cl_main.c:3558): banner, console, disconnected,
    /// input, then hunk users (renderer/UI/sound) via host calls.
    pub fn client_init(&mut self) -> Effects {
        self.cgame.screen_initialized = true;
        let mut effects = Vec::new();
        if !self.settings.init_banner_printed {
            Self::console(
                &mut effects,
                b"----- Client Initialization -----\n".to_vec(),
                false,
            );
        }
        if !self.lifecycle.running {
            self.clear_parse_state();
            self.state = SessionState::Disconnected;
        }
        self.realtime_ms = 0;
        self.lifecycle.running = true;
        self.lifecycle.renderer_started = true;
        self.lifecycle.ui_started = true;
        self.lifecycle.sound_started = true;
        for call in [
            LifecycleCall::InitConsole,
            LifecycleCall::InitInput,
            LifecycleCall::InitRenderer,
            LifecycleCall::InitUi,
            LifecycleCall::InitSound,
        ] {
            effects.push(Effect::Lifecycle { call });
        }
        Self::done(effects)
    }

    /// CL_ShutdownAll + CL_Shutdown (cl_main.c:1212,3783): AVI,
    /// record, sounds, cgame, UI, renderer, sound, input, console.
    pub fn client_shutdown(&mut self, final_msg: &[u8], disconnect: bool) -> Effects {
        if !self.lifecycle.running {
            return Self::done(Vec::new());
        }
        let mut effects = Vec::new();
        let mut banner = b"----- Client Shutdown (".to_vec();
        banner.extend_from_slice(final_msg);
        banner.extend_from_slice(b") -----\n");
        Self::console(&mut effects, banner, false);
        if self.lifecycle.shutdown_recursive {
            Self::console(
                &mut effects,
                b"WARNING: Recursive shutdown\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        self.lifecycle.shutdown_recursive = true;
        if disconnect {
            effects.extend(self.drop_to_menu(true).effects);
        }
        if self.lifecycle.avi_recording {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::CloseAvi,
            });
            self.lifecycle.avi_recording = false;
        }
        if self.demo_recording {
            effects.extend(self.stop_record().effects);
        }
        for call in [
            LifecycleCall::DisableSounds,
            LifecycleCall::ShutdownCgame,
            LifecycleCall::ShutdownUi,
            LifecycleCall::ShutdownRenderer,
            LifecycleCall::ShutdownSound,
            LifecycleCall::ShutdownInput,
            LifecycleCall::ShutdownConsole,
        ] {
            effects.push(Effect::Lifecycle { call });
        }
        self.lifecycle.ui_started = false;
        self.lifecycle.renderer_started = false;
        self.lifecycle.sound_started = false;
        self.lifecycle.running = false;
        self.lifecycle.shutdown_recursive = false;
        self.input.catcher = 0;
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::ShutdownTail,
        });
        Self::console(&mut effects, b"-----------------------\n".to_vec(), false);
        Self::done(effects)
    }

    /// CL_Disconnect(showMainMenu) retained-call order around the
    /// packet disconnect in `disconnect`: record stop, voice
    /// cleanup, menu none, cinematic stop, sound clear, packets,
    /// AVI close after screen update. Drop-to-menu is this path.
    pub fn drop_to_menu(&mut self, show_main_menu: bool) -> Effects {
        if !self.lifecycle.running {
            return Self::done(Vec::new());
        }
        let mut effects = vec![Effect::Lifecycle {
            call: LifecycleCall::DisconnectHead { show_main_menu },
        }];
        if self.demo_recording {
            effects.extend(self.stop_record().effects);
        }
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::VoiceCleanup,
        });
        if show_main_menu && self.lifecycle.ui_started {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::SetNoMenu,
            });
        }
        for call in [
            LifecycleCall::StopCinematic,
            LifecycleCall::ClearSoundBuffer,
        ] {
            effects.push(Effect::Lifecycle { call });
        }
        self.cgame.cinematic = false;
        effects.extend(self.disconnect(b"drop").effects);
        if self.lifecycle.avi_recording {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::UpdateScreen,
            });
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::CloseAvi,
            });
            self.lifecycle.avi_recording = false;
        }
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::DisconnectTail { show_main_menu },
        });
        Self::done(effects)
    }

    /// ERR_DROP (common.c:324): server shutdown wording, client
    /// drop to menu, frame aborted. Returned as effects/requests;
    /// the caller stops the frame, no longjmp.
    pub fn error_drop(&mut self, message: &[u8]) -> Effects {
        // Com_Error(ERR_DROP) itself prints, SV_Shutdowns,
        // CL_Disconnects and CL_FlushMemorys (common.c:324-336).
        // Domain returns only the typed error; host raises after
        // Rust returns, so those legs run exactly once in C.
        Self::done(vec![Effect::Error {
            code: 1,
            reason: message.to_vec(),
        }])
    }

    /// CL_MapLoading (cl_main.c:1288): local map load keeps a
    /// localhost connection, otherwise disconnects and challenges
    /// localhost with no challenge, screen updated either way.
    pub fn map_loading(&mut self, mapname: &[u8], now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        if self.lifecycle.dedicated {
            self.state = SessionState::Disconnected;
            self.input.catcher = super::KEYCATCH_CONSOLE;
            return Self::done(Vec::new());
        }
        if !self.lifecycle.running {
            return Self::done(Vec::new());
        }
        self.input.catcher = 0;
        let localhost = self
            .server_facts
            .as_ref()
            .is_some_and(|f| f.locality == netcode::transport::Locality::Local);
        let connected = matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        );
        let mut effects = Vec::new();
        if connected && localhost {
            self.state = SessionState::Connected;
            self.server_message.clear();
            self.configstrings.clear();
            self.configstrings_generation = self.configstrings_generation.wrapping_add(1);
            self.last_packet_sent_ms = -9999;
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::UpdateScreen,
            });
        } else {
            // C resolves localhost into clc.serverAddress after
            // CL_Disconnect (cl_main.c:1314-1320); the host set
            // that endpoint before this call, preserve it across
            // the drop.
            let server = self.server;
            let server_facts = self.server_facts.clone();
            effects.extend(self.drop_to_menu(true).effects);
            self.server = server;
            self.server_facts = server_facts;
            self.state = SessionState::Challenging;
            self.challenge = 0;
            self.input.catcher = 0;
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::UpdateScreen,
            });
            self.connect_time_ms = now_ms.wrapping_sub(3000);
            effects.extend(self.check_for_resend(now_ms).effects);
        }
        self.mapname = mapname.to_vec();
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::LoadMap {
                mapname: mapname.to_vec(),
            },
        });
        Self::done(effects)
    }

    /// Local server start/stop interaction: map loading first on
    /// start (SV_SpawnServer calls CL_MapLoading), shutdown
    /// wording on stop, client drops only when connected local.
    pub fn local_server(&mut self, start: bool, mapname: &[u8], now_ms: i32) -> Effects {
        if start {
            let mut effects = self.map_loading(mapname, now_ms).effects;
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::LocalServerStart {
                    mapname: mapname.to_vec(),
                },
            });
            self.lifecycle.local_server_running = true;
            self.settings.local_server = true;
            Self::done(effects)
        } else {
            let mut effects = Vec::new();
            if self.lifecycle.local_server_running {
                effects.push(Effect::Lifecycle {
                    call: LifecycleCall::LocalServerStop {
                        reason: b"Server quit".to_vec(),
                    },
                });
            }
            self.lifecycle.local_server_running = false;
            self.settings.local_server = false;
            effects.extend(self.drop_to_menu(true).effects);
            Self::done(effects)
        }
    }

    /// CL_Vid_Restart_f (cl_main.c:1944) order; filesystem
    /// conditional restart is the host fact `fs_restarted`: when it
    /// restarted, C returns early with no shutdown/startup.
    pub fn vid_restart(&mut self, fs_restarted: bool, paks: &super::PakFacts) -> Effects {
        let mut effects = self.vid_restart_begin().effects;
        effects.extend(self.vid_restart_finish(fs_restarted, paks).effects);
        Self::done(effects)
    }
    /// Pre-legs before FS_ConditionalRestart (cl_main.c:1944-1958).
    pub fn vid_restart_begin(&mut self) -> Effects {
        let mut effects = Vec::new();
        if self.lifecycle.avi_recording {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::CloseAvi,
            });
            self.lifecycle.avi_recording = false;
        }
        if self.demo_recording {
            effects.extend(self.stop_record().effects);
        }
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::StopAllSounds,
        });
        Self::done(effects)
    }
    /// After host FS_ConditionalRestart fact. True is C early return.
    /// False emits one retained primitive; domain mirrors started
    /// flags and does not also shutdown/init/cp (primitive does).
    pub fn vid_restart_finish(&mut self, fs_restarted: bool, _paks: &super::PakFacts) -> Effects {
        if fs_restarted {
            return Self::done(Vec::new());
        }
        self.lifecycle.renderer_started = true;
        self.lifecycle.ui_started = true;
        self.lifecycle.sound_started = true;
        self.input.paused = false;
        Self::done(vec![Effect::Lifecycle {
            call: LifecycleCall::VidRestartPrimitive,
        }])
    }
    pub fn snd_restart(&mut self, fs_restarted: bool, paks: &super::PakFacts) -> Effects {
        let mut effects = self.snd_restart_begin().effects;
        effects.extend(self.vid_restart_finish(fs_restarted, paks).effects);
        Self::done(effects)
    }
    pub fn snd_restart_begin(&mut self) -> Effects {
        self.lifecycle.sound_started = false;
        let mut effects = vec![Effect::Lifecycle {
            call: LifecycleCall::SndShutdownPrimitive,
        }];
        effects.extend(self.vid_restart_begin().effects);
        Self::done(effects)
    }

    /// CL_Frame time leg (cl_main.c:3082-3087): the domain owns
    /// `cls.realtime` and accumulates it by this frame's frametime,
    /// exactly `cls.realtime += cls.frametime`. A caller clock
    /// reading never assigns it, so a stale, jumpy, or backwards
    /// `now_ms` cannot move realtime backwards or skip it ahead;
    /// frame legs (timeout, sendcmd, resend, cgame time) all read
    /// the accumulated value this returns.
    pub fn advance_frame_time(&mut self, msec: i32) -> i32 {
        self.lifecycle.real_frametime_ms = msec;
        self.lifecycle.frametime_ms = msec;
        self.realtime_ms = self.realtime_ms.wrapping_add(msec);
        self.realtime_ms
    }

    /// Observe a caller clock reading outside a frame (packet
    /// arrival, demo feed, standalone sendcmd/cgame leg). C stamps
    /// those with the current `cls.realtime`; the host API instead
    /// hands the arrival reading in, so it is adopted only when it
    /// is ahead of the accumulated realtime. Realtime is therefore
    /// monotonic (wrapping-aware) across frame accumulation and
    /// packet stamps alike, and `last_packet_ms`/ping arithmetic
    /// stays in the one domain clock.
    pub fn observe_time(&mut self, now_ms: i32) -> i32 {
        if now_ms.wrapping_sub(self.realtime_ms) > 0 {
            self.realtime_ms = now_ms;
        }
        self.realtime_ms
    }

    /// CL_Frame auto-record leg (cl_main.c:3043-3080), run after
    /// the menu/AVI retained head and before realtime advances:
    /// active and not recording/playing starts a demo named
    /// `stamp-server-map` (first `:` in the server name becomes
    /// `.`, map basename without extension); not active while
    /// recording stops it. Owner: the client demo recorder domain
    /// (`start_record`/`stop_record` file effects follow the
    /// lifecycle call in the same ordered effects); the host stamp
    /// is `settings.auto_record_stamp`.
    pub fn frame_auto_record(&mut self, paks: &super::PakFacts) -> Effects {
        let mut effects = Vec::new();
        if !self.settings.auto_record_demo {
            return Self::done(effects);
        }
        if self.state == SessionState::Active && !self.demo_recording && !self.demo_playing {
            let mut server = if !self.settings.server_name.is_empty() {
                self.settings.server_name.clone()
            } else if let Some(facts) = &self.server_facts {
                facts.display.clone()
            } else {
                Vec::new()
            };
            if let Some(colon) = server.iter().position(|&b| b == b':') {
                server[colon] = b'.';
            }
            let map = self.mapname.rsplit(|&b| b == b'/').next().unwrap_or(&[]);
            let map = match map.iter().rposition(|&b| b == b'.') {
                Some(dot) => &map[..dot],
                None => map,
            };
            let mut name = self.settings.auto_record_stamp.clone();
            name.push(b'-');
            name.extend_from_slice(&server);
            name.push(b'-');
            name.extend_from_slice(map);
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::StartAutoRecordDemo { name: name.clone() },
            });
            effects.extend(self.start_record(Some(&name), paks).effects);
        } else if self.state != SessionState::Active && self.demo_recording {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::StopAutoRecordDemo,
            });
            effects.extend(self.stop_record().effects);
        }
        Self::done(effects)
    }

    /// CL_Frame retained order after domain legs (timeout, sendcmd,
    /// resend, cgame time are runtime-performed in that order):
    /// menu bring-up, AVI, screen, audio, voice, cinematic, console.
    pub fn frame_retained_calls(&mut self, msec: i32) -> Vec<LifecycleCall> {
        let mut calls = Vec::new();
        if self.state == SessionState::Disconnected
            && self.input.catcher & super::KEYCATCH_UI == 0
            && !self.lifecycle.local_server_running
            && self.lifecycle.ui_started
        {
            calls.push(LifecycleCall::StopAllSounds);
            calls.push(LifecycleCall::SetMainMenu);
        }
        if self.lifecycle.avi_recording
            && (self.state == SessionState::Active || self.settings.timedemo)
            && msec != 0
        {
            calls.push(LifecycleCall::AviFrame);
        }
        calls
    }

    pub fn frame_tail_calls(&self) -> Vec<LifecycleCall> {
        vec![
            LifecycleCall::UpdateScreen,
            LifecycleCall::AudioUpdate,
            LifecycleCall::VoiceFrame,
            LifecycleCall::RunCinematic,
            LifecycleCall::ConsoleRun,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PakFacts;

    fn running() -> ClientCore {
        let mut core = ClientCore::default();
        core.client_init();
        core
    }
    fn calls(effects: &Effects) -> Vec<LifecycleCall> {
        effects
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Lifecycle { call } => Some(call.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn init_shutdown_order_and_wording() {
        let mut core = ClientCore::default();
        let init = core.client_init();
        assert!(
            matches!(&init.effects[0], Effect::Console { line, .. } if line.starts_with(b"----- Client Initialization"))
        );
        assert_eq!(
            calls(&init),
            vec![
                LifecycleCall::InitConsole,
                LifecycleCall::InitInput,
                LifecycleCall::InitRenderer,
                LifecycleCall::InitUi,
                LifecycleCall::InitSound
            ]
        );
        let shut = core.client_shutdown(b"quit", true);
        assert!(calls(&shut).contains(&LifecycleCall::ShutdownCgame));
        assert!(!core.lifecycle.running);
        assert!(core.client_shutdown(b"again", true).effects.is_empty());
    }

    #[test]
    fn map_loading_local_and_remote_paths() {
        let mut core = running();
        let fx = core.map_loading(b"oa_shouse", 10_000);
        assert_eq!(core.state, SessionState::Challenging);
        assert!(calls(&fx).contains(&LifecycleCall::UpdateScreen));
        assert!(matches!(
            calls(&fx).last(),
            Some(LifecycleCall::LoadMap { .. })
        ));
        core.lifecycle.dedicated = true;
        core.map_loading(b"x", 0);
        assert_eq!(core.state, SessionState::Disconnected);
        assert_eq!(core.input.catcher, crate::KEYCATCH_CONSOLE);
    }

    #[test]
    fn restart_and_error_drop() {
        let mut core = running();
        core.state = SessionState::Active;
        core.mapname = b"oa_shouse".to_vec();
        // One retained primitive, no duplicate shutdown/init/cp legs.
        let fx = core.vid_restart(false, &PakFacts::default());
        let order = calls(&fx);
        assert_eq!(
            order
                .iter()
                .filter(|c| **c == LifecycleCall::VidRestartPrimitive)
                .count(),
            1
        );
        assert!(!order.contains(&LifecycleCall::ShutdownUi));
        assert!(!order.contains(&LifecycleCall::InitRenderer));
        let early = core.vid_restart(true, &PakFacts::default());
        assert!(!calls(&early).contains(&LifecycleCall::VidRestartPrimitive));
        let snd = core.snd_restart(false, &PakFacts::default());
        assert_eq!(
            calls(&snd)
                .iter()
                .filter(|c| **c == LifecycleCall::SndShutdownPrimitive)
                .count(),
            1
        );
        assert_eq!(
            calls(&snd)
                .iter()
                .filter(|c| **c == LifecycleCall::VidRestartPrimitive)
                .count(),
            1
        );
        // Com_Error performs server shutdown/disconnect/flush itself;
        // domain emits only typed ERR_DROP to avoid double legs.
        core.lifecycle.local_server_running = true;
        let fx = core.error_drop(b"boom");
        assert_eq!(
            fx.effects,
            vec![Effect::Error {
                code: 1,
                reason: b"boom".to_vec()
            }]
        );
        // Disconnect head/tail exactly once around packet leg.
        let fx = core.drop_to_menu(true);
        assert_eq!(
            calls(&fx)
                .iter()
                .filter(|c| matches!(c, LifecycleCall::DisconnectHead { .. }))
                .count(),
            1
        );
        assert_eq!(
            calls(&fx)
                .iter()
                .filter(|c| matches!(c, LifecycleCall::DisconnectTail { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn realtime_accumulates_by_frametime_and_never_goes_backwards() {
        let mut core = running();
        assert_eq!(core.realtime_ms, 0);
        assert_eq!(core.advance_frame_time(16), 16);
        assert_eq!(core.advance_frame_time(16), 32);
        assert_eq!(core.lifecycle.frametime_ms, 16);
        assert_eq!(core.lifecycle.real_frametime_ms, 16);
        // A packet/connect clock reading ahead is observed; a
        // stale or backwards reading cannot move realtime back,
        // and accumulation continues from the observed value.
        assert_eq!(core.observe_time(1_000), 1_000);
        assert_eq!(core.observe_time(500), 1_000);
        assert_eq!(core.observe_time(1_000), 1_000);
        assert_eq!(core.advance_frame_time(50), 1_050);
        // Wrapping accumulation, as C int realtime.
        core.realtime_ms = i32::MAX - 10;
        assert_eq!(core.advance_frame_time(20), i32::MIN + 9);
    }

    #[test]
    fn frame_auto_record_start_stop_named_owner() {
        let mut core = running();
        core.settings.auto_record_demo = true;
        core.settings.auto_record_stamp = b"20261224210000".to_vec();
        core.settings.server_name = b"203.0.113.1:27960".to_vec();
        core.mapname = b"maps/oa_shouse.bsp".to_vec();
        // Not active yet: nothing starts.
        assert!(
            core.frame_auto_record(&PakFacts::default())
                .effects
                .is_empty()
        );
        core.state = SessionState::Active;
        let fx = core.frame_auto_record(&PakFacts::default());
        let name = b"20261224210000-203.0.113.1.27960-oa_shouse".to_vec();
        assert_eq!(
            calls(&fx),
            vec![LifecycleCall::StartAutoRecordDemo { name: name.clone() }]
        );
        assert!(core.demo_recording);
        let mut file = b"demos/".to_vec();
        file.extend_from_slice(&name);
        file.extend_from_slice(b".dm_71");
        assert!(
            fx.effects
                .iter()
                .any(|e| matches!(e, Effect::FileCreate { path } if *path == file))
        );
        // Already recording while active: no second start.
        assert!(
            core.frame_auto_record(&PakFacts::default())
                .effects
                .is_empty()
        );
        // Leaving active stops it, lifecycle call first.
        core.state = SessionState::Primed;
        let fx = core.frame_auto_record(&PakFacts::default());
        assert_eq!(calls(&fx), vec![LifecycleCall::StopAutoRecordDemo]);
        assert!(!core.demo_recording);
        assert!(
            fx.effects
                .iter()
                .any(|e| matches!(e, Effect::FileClose { path } if *path == file))
        );
        // Demo playback never auto-records; setting off never does.
        core.state = SessionState::Active;
        core.demo_playing = true;
        assert!(
            core.frame_auto_record(&PakFacts::default())
                .effects
                .is_empty()
        );
        core.demo_playing = false;
        core.settings.auto_record_demo = false;
        assert!(
            core.frame_auto_record(&PakFacts::default())
                .effects
                .is_empty()
        );
        assert!(!core.demo_recording);
    }
}
