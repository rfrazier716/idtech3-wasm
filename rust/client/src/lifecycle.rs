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
    FlushMemory,      // CL_FlushMemory raising request
    LoadMap { mapname: Vec<u8> },
    LocalServerStart { mapname: Vec<u8> },
    LocalServerStop { reason: Vec<u8> },
    RestartRenderer,
    RestartSound,
    UpdateScreen,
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
        let mut effects = Vec::new();
        Self::console(
            &mut effects,
            b"----- Client Initialization -----\n".to_vec(),
            false,
        );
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
        let mut effects = Vec::new();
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
        Self::done(effects)
    }

    /// ERR_DROP (common.c:324): server shutdown wording, client
    /// drop to menu, frame aborted. Returned as effects/requests;
    /// the caller stops the frame, no longjmp.
    pub fn error_drop(&mut self, message: &[u8]) -> Effects {
        let mut effects = Vec::new();
        if self.lifecycle.local_server_running {
            let mut reason = b"Server crashed: ".to_vec();
            reason.extend_from_slice(message);
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::LocalServerStop { reason },
            });
            self.lifecycle.local_server_running = false;
        }
        let mut line = message.to_vec();
        line.push(b'\n');
        Self::console(&mut effects, line, false);
        effects.extend(self.drop_to_menu(true).effects);
        effects.push(Effect::Error {
            reason: message.to_vec(),
        });
        Self::done(effects)
    }

    /// CL_MapLoading (cl_main.c:1288): local map load keeps a
    /// localhost connection, otherwise disconnects and challenges
    /// localhost with no challenge, screen updated either way.
    pub fn map_loading(&mut self, mapname: &[u8], now_ms: i32) -> Effects {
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
            self.last_packet_sent_ms = -9999;
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::UpdateScreen,
            });
        } else {
            effects.extend(self.drop_to_menu(true).effects);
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
        effects.push(Effect::RestartFilesystem {
            checksum_feed: self.checksum_feed,
            conditional: true,
        });
        if fs_restarted {
            return Self::done(effects);
        }
        for call in [
            LifecycleCall::ShutdownUi,
            LifecycleCall::ShutdownCgame,
            LifecycleCall::ShutdownRenderer,
        ] {
            effects.push(Effect::Lifecycle { call });
        }
        self.lifecycle.renderer_started = false;
        self.lifecycle.ui_started = false;
        self.input.paused = false;
        for call in [
            LifecycleCall::InitRenderer,
            LifecycleCall::InitUi,
            LifecycleCall::InitSound,
        ] {
            effects.push(Effect::Lifecycle { call });
        }
        self.lifecycle.renderer_started = true;
        self.lifecycle.ui_started = true;
        self.lifecycle.sound_started = true;
        let connected = matches!(
            self.state,
            SessionState::Loading | SessionState::Primed | SessionState::Active
        );
        if connected && !self.cgame.cinematic {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::LoadMap {
                    mapname: self.mapname.clone(),
                },
            });
            effects.extend(self.send_pure_checksums(paks).effects);
        }
        Self::done(effects)
    }

    /// CL_Snd_Restart_f: sound shutdown, then vid_restart (sound
    /// reinitializes there). Handles invalidate, hence full path.
    pub fn snd_restart(&mut self, fs_restarted: bool, paks: &super::PakFacts) -> Effects {
        let mut effects = vec![Effect::Lifecycle {
            call: LifecycleCall::ShutdownSound,
        }];
        self.lifecycle.sound_started = false;
        effects.extend(self.vid_restart(fs_restarted, paks).effects);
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
        let fx = core.vid_restart(false, &PakFacts::default());
        let order = calls(&fx);
        assert!(
            order.iter().position(|c| *c == LifecycleCall::ShutdownUi)
                < order.iter().position(|c| *c == LifecycleCall::InitRenderer)
        );
        assert!(core.vid_restart(true, &PakFacts::default()).effects.len() < fx.effects.len());
        core.lifecycle.local_server_running = true;
        let fx = core.error_drop(b"boom");
        assert!(matches!(
            calls(&fx).first(),
            Some(LifecycleCall::LocalServerStop { .. })
        ));
        assert_eq!(core.state, SessionState::Disconnected);
    }
}
