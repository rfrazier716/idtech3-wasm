//! Client domain state for the 7.2 client host cutover.
//!
//! M5.4 scaffold: signatures and state shapes only. Bodies land slice by
//! slice in M6; each stub names the slice that fills it. This crate is
//! domain state, not composition: no VM ownership, no renderer/audio/UI
//! calls, no socket or DataChannel vocabulary. Transport arrives as
//! opaque endpoints and datagram bytes from `netcode::transport`.
//! Prediction movement stays in the cgame guest.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use abi::{EntityState, PlayerState, Word};
use alloc::{format, vec::Vec};
use netcode::channel::{Link, Receiving, Sending};
use netcode::transport::{Destination, EndpointFacts, EndpointId, IpFacts, Locality};
use netcode::{Framing, Writer};

mod cgame;
mod input;
mod lifecycle;
mod parse;

pub use cgame::{CgameState, ScreenCall, ScreenFacts, ScreenState, StereoFrame};
pub use input::{
    InjectedCmd, InputAction, InputState, KEYCATCH_CGAME, KEYCATCH_CONSOLE, KEYCATCH_MESSAGE,
    KEYCATCH_UI, KEYNAMES, KeyButton, MAX_KEYS, OutPacket, PredictionTiming, key_for_name,
    keynum_to_string,
};
pub use lifecycle::{Lifecycle, LifecycleCall};

/// Connection/session state, named for behavior rather than mirrored
/// from `clientConnection_t`/`clientActive_t` fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionState {
    #[default]
    Disconnected,
    Challenging,
    Connecting,
    Connected,
    Loading,
    Primed,
    Active,
    Demo,
}

/// Plain-value settings the runtime console API supplies. Never a
/// `cvar_t *`; cvars/commands/console remain 8.1.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientSettings {
    pub rate: i32,
    pub snaps: i32,
    pub max_packets: i32,
    pub packet_dup: i32,
    pub timeout_ms: i32,
    pub paused: bool,
    pub pure: bool,
    pub userinfo: Vec<u8>,
    // M6.1 additions (recorded in progress): plain values the console
    // API supplies so domain code never reads cvars or sockets.
    pub protocol: i32,
    pub legacy_protocol: i32,
    pub gamename: Vec<u8>,
    pub qport: i32,
    pub client_challenge: i32,
    pub server_name: Vec<u8>,
    pub standalone: bool,
    /// Retained CL_Init already printed the init banner/Complete
    /// (cl_main.c:3559,3773); domain must not print a second one.
    pub init_banner_printed: bool,
    pub anonymous: i32,
    pub cdkey: Vec<u8>,
    pub authorize_endpoint: Option<EndpointId>,
    pub authorize_facts: Option<EndpointFacts>,
    pub authorize_name: Vec<u8>,
    pub motd_enabled: bool,
    pub motd_endpoint: Option<EndpointId>,
    pub motd_facts: Option<EndpointFacts>,
    pub motd_resolve_failed: bool,
    pub motd_name: Vec<u8>,
    pub master_servers: Vec<Vec<u8>>,
    pub net_enabled_v4: bool,
    pub max_ping: i32,
    pub server_status_resend_ms: i32,
    pub motd_challenge: Vec<u8>,
    pub renderer: Vec<u8>,
    pub version: Vec<u8>,
    pub rcon_password: Vec<u8>,
    pub rcon_endpoint: Option<EndpointId>,
    // M6.2 plain values (recorded in progress).
    pub allow_download: i32,
    pub auto_record_demo: bool,
    /// Host-refreshed `Com_RealTime` stamp (`%04d%02d%02d%02d%02d%02d`,
    /// cl_main.c:3056-3063) for the auto-record demo name. Calendar
    /// formatting is the platform/host leg; the domain only assembles
    /// `stamp-server-map` (cl_main.c:3072-3073). Empty until the host
    /// supplies it.
    pub auto_record_stamp: Vec<u8>,
    pub synchronous_clients: bool,
    pub local_server: bool,
    pub shownet: i32,
    pub timedemo: bool,
    pub timedemo_log: Vec<u8>,
    pub fs_game: Vec<u8>,
    pub next_demo: Vec<u8>,
    pub ui_record_sp_demo: bool,
    // M6.3 plain values (cl_main.c:3601-3672 defaults).
    pub yaw_speed: f32,
    pub pitch_speed: f32,
    pub angle_speed_key: f32,
    pub run: bool,
    pub sensitivity: f32,
    pub mouse_accel: f32,
    pub freelook: bool,
    pub mouse_accel_style: i32,
    pub mouse_accel_offset: f32,
    pub show_mouse_rate: bool,
    pub mouse_pitch: f32,
    pub mouse_yaw: f32,
    pub mouse_forward: f32,
    pub mouse_side: f32,
    pub mouse_filter: bool,
    pub joy_pitch: f32,
    pub joy_yaw: f32,
    pub joy_forward: f32,
    pub joy_side: f32,
    pub joy_up: f32,
    pub joy_pitch_axis: i32,
    pub joy_yaw_axis: i32,
    pub joy_forward_axis: i32,
    pub joy_side_axis: i32,
    pub joy_up_axis: i32,
    pub lan_force_packets: bool,
    pub no_delta: bool,
    pub show_send: bool,
    pub debug_move: i32,
    pub time_nudge: i32,
    pub show_time_delta: bool,
    pub timescale: f32,
    pub freeze_demo: bool,
    // M6.4 plain values.
    pub active_action: Vec<u8>,
    pub rcon_address: Vec<u8>,
    pub cdkey_name: Vec<u8>,
    pub debug_graph: bool,
    pub time_graph: bool,
    pub memory_remaining: i32,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            rate: 25_000,
            snaps: 20,
            max_packets: 30,
            packet_dup: 1,
            timeout_ms: 60_000,
            paused: false,
            pure: true,
            userinfo: Vec::new(),
            protocol: 71,
            legacy_protocol: 0,
            gamename: b"Quake3Arena".to_vec(),
            qport: 0,
            client_challenge: 0,
            server_name: Vec::new(),
            standalone: false,
            init_banner_printed: false,
            anonymous: 0,
            cdkey: Vec::new(),
            authorize_endpoint: None,
            authorize_facts: None,
            authorize_name: b"authorize.quake3arena.com".to_vec(),
            motd_enabled: true,
            motd_endpoint: None,
            motd_facts: None,
            motd_resolve_failed: false,
            motd_name: b"update.quake3arena.com".to_vec(),
            master_servers: alloc::vec![Vec::new(); 5],
            net_enabled_v4: true,
            max_ping: 800,
            server_status_resend_ms: 750,
            motd_challenge: Vec::new(),
            renderer: Vec::new(),
            version: Vec::new(),
            rcon_password: Vec::new(),
            rcon_endpoint: None,
            allow_download: 1,
            auto_record_demo: false,
            auto_record_stamp: Vec::new(),
            synchronous_clients: false,
            local_server: false,
            shownet: 0,
            timedemo: false,
            timedemo_log: Vec::new(),
            fs_game: Vec::new(),
            next_demo: Vec::new(),
            ui_record_sp_demo: false,
            yaw_speed: 140.0,
            pitch_speed: 140.0,
            angle_speed_key: 1.5,
            run: true,
            sensitivity: 5.0,
            mouse_accel: 0.0,
            freelook: true,
            mouse_accel_style: 0,
            mouse_accel_offset: 5.0,
            show_mouse_rate: false,
            mouse_pitch: 0.022,
            mouse_yaw: 0.022,
            mouse_forward: 0.25,
            mouse_side: 0.25,
            mouse_filter: false,
            joy_pitch: 0.022,
            joy_yaw: -0.022,
            joy_forward: -0.25,
            joy_side: 0.25,
            joy_up: 0.0,
            joy_pitch_axis: 3,
            joy_yaw_axis: 2,
            joy_forward_axis: 1,
            joy_side_axis: 0,
            joy_up_axis: 4,
            lan_force_packets: true,
            no_delta: false,
            show_send: false,
            debug_move: 0,
            time_nudge: 0,
            show_time_delta: false,
            timescale: 1.0,
            freeze_demo: false,
            active_action: Vec::new(),
            rcon_address: Vec::new(),
            cdkey_name: Vec::new(),
            debug_graph: false,
            time_graph: false,
            memory_remaining: 0,
        }
    }
}

/// One server-browser entry. Identity and spelling come from transport
/// endpoint facts; retained `cl_ui.c` (8.1) reads these through
/// `engine::client::ClientHost`, never through `net_ip.c`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub endpoint: EndpointFacts,
    pub hostname: Vec<u8>,
    pub mapname: Vec<u8>,
    pub game: Vec<u8>,
    pub clients: i32,
    pub max_clients: i32,
    pub ping_ms: i32,
    pub favorite: bool,
    pub local: bool,
    pub visible: bool,
    pub game_type: i32,
    pub net_type: i32,
    pub min_ping: i32,
    pub max_ping: i32,
    pub punkbuster: i32,
    pub human_players: i32,
    pub need_pass: i32,
    /// Raw retained netadr hex from the cache seed, so a
    /// save/reload roundtrip preserves address identity even
    /// when the display name no longer resolves.
    pub raw_adr: Vec<u8>,
}

impl BrowserEntry {
    pub fn new(endpoint: EndpointFacts) -> Self {
        Self {
            endpoint,
            hostname: Vec::new(),
            mapname: Vec::new(),
            game: Vec::new(),
            clients: 0,
            max_clients: 0,
            ping_ms: -1,
            favorite: false,
            local: false,
            visible: false,
            game_type: 0,
            net_type: 0,
            min_ping: 0,
            max_ping: 0,
            punkbuster: 0,
            human_players: 0,
            need_pass: 0,
            raw_adr: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserList {
    Local,
    Global,
    Favorites,
}

/// Download state for one referenced pak.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DownloadState {
    #[default]
    Idle,
    Requested {
        name: Vec<u8>,
    },
    Receiving {
        name: Vec<u8>,
        received: u32,
        total: u32,
    },
    Refused {
        name: Vec<u8>,
        reason: Vec<u8>,
    },
    Complete {
        name: Vec<u8>,
    },
}

/// Demo record/playback state. Demo playback is a client input source,
/// not a transport adapter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DemoState {
    #[default]
    None,
    Recording {
        name: Vec<u8>,
    },
    Playing {
        name: Vec<u8>,
        time_ms: i32,
    },
    Timedemo {
        name: Vec<u8>,
        frames: u32,
    },
}

/// One usercmd as domain state. Wire encoding is `netcode`'s; movement
/// meaning is the cgame guest's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserCmd {
    pub server_time_ms: i32,
    pub angles: [i32; 3],
    pub buttons: u32,
    pub weapon: u8,
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

/// Snapshot ring summary the host and cgame trap route read. Entity and
/// player payloads stay guest/protocol views, not mirrored C structs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotSummary {
    pub server_time_ms: i32,
    pub message_num: i32,
    pub delta_num: i32,
    pub valid: bool,
}

/// One parsed snapshot: player/entity payloads are protocol state
/// (abi word views), not mirrored C host structs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub summary: SnapshotSummary,
    pub snap_flags: i32,
    pub server_command_num: i32,
    pub ping: i32,
    pub areamask: [u8; 32],
    pub areamask_len: usize,
    pub player: PlayerState,
    pub entities: Vec<EntityState>,
    pub parse_entities_num: i32,
}
impl Default for Snapshot {
    fn default() -> Self {
        Self {
            summary: SnapshotSummary::default(),
            snap_flags: 0,
            server_command_num: 0,
            ping: 0,
            areamask: [0; 32],
            areamask_len: 0,
            player: [Word::default(); 117],
            entities: Vec::new(),
            parse_entities_num: 0,
        }
    }
}

/// Timedemo counters (cl_cgame.c CL_CalcViewValues timedemo leg).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timedemo {
    pub frames: i32,
    pub start_ms: i32,
    pub base_time_ms: i32,
    pub last_frame_ms: i32,
    pub min_duration: i32,
    pub max_duration: i32,
    pub durations: Vec<u8>,
}

/// Outcome of a domain step. `Unimplemented` names the M6 slice that
/// fills the body; it must never reach the product flip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Done,
    Unimplemented(&'static str),
}

/// One ordered effect a domain step asks the host to perform. M6.1
/// acceptance compares datagrams, console lines, refusal wording, and
/// state transitions in order, so effects are values, not side
/// channels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Send {
        to: Destination,
        bytes: Vec<u8>,
    },
    Console {
        line: Vec<u8>,
        developer: bool,
    },
    /// Command text to run, not to print (`Cbuf_AddText`): a key
    /// bound to anything but a button.
    Command {
        line: Vec<u8>,
    },
    /// Captured command output routed to a seat, packet, or console.
    RedirectOutput {
        target: RedirectTarget,
        bytes: Vec<u8>,
    },
    /// Com_Error code/reason (q_shared.h ERR_*): 1 ERR_DROP,
    /// 2 ERR_SERVERDISCONNECT, 3 ERR_DISCONNECT. Host raises only
    /// after Rust entry returns; code 0 is a non-raising refusal
    /// used only where C itself does not Com_Error.
    Error {
        code: i32,
        reason: Vec<u8>,
    },
    /// Host file boundary: downloads and demo files. Domain code
    /// never touches a filesystem; the host performs these in order.
    FileCreate {
        path: Vec<u8>,
    },
    FileAppend {
        path: Vec<u8>,
        bytes: Vec<u8>,
    },
    FileRename {
        from: Vec<u8>,
        to: Vec<u8>,
    },
    FileClose {
        path: Vec<u8>,
    },
    /// FS_ConditionalRestart / FS_Restart with checksum feed.
    RestartFilesystem {
        checksum_feed: i32,
        conditional: bool,
    },
    /// Downloads complete: host loads map/cgame (M6.4/M6.5 perform),
    /// then pure checksums and three packet writes follow in core.
    LoadLevel {
        mapname: Vec<u8>,
        checksum_feed: i32,
        client_num: i32,
    },
    /// M6.5 ordered lifecycle/retained-service call.
    Lifecycle {
        call: LifecycleCall,
    },
    /// E4.5 received VoIP packet value (svc_voipOpus):
    /// host decodes through audio VoipReceive and settles
    /// raw-stream playback legs. Client stays codec-free.
    Voice {
        sender: i32,
        generation: i32,
        sequence: i32,
        frames: i32,
        flags: i32,
        data: Vec<u8>,
    },
}

/// E4.5 outgoing VoIP packet value, wire fields as in
/// clc_voipOpus writing (cl_input.c). Capture and encode
/// live in audio; the client owns packet writing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OutgoingVoice {
    pub generation: i32,
    pub sequence: i32,
    pub frames: i32,
    pub targets: [u8; 8],
    pub flags: i32,
    pub data: Vec<u8>,
}

/// Where captured command output belongs. There is no client-seat
/// arm: M6.1 proved that shape was dead scaffolding with no C or Rust
/// producer; seat output rides server commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectTarget {
    None,
    Packet(EndpointId),
}

/// Ordered effects plus the step outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effects {
    pub effects: Vec<Effect>,
    pub step: Option<Step>,
}

impl Effects {
    pub fn unimplemented(slice: &'static str) -> Self {
        Self {
            effects: Vec::new(),
            step: Some(Step::Unimplemented(slice)),
        }
    }
}

/// Pure/download/pak identity facts M6.1 judges from. Names and
/// checksums are separate fields; the PakChecksums mismatch is fixed
/// by feeding names here, never checksum numbers as names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PakFacts {
    pub referenced_names: Vec<Vec<u8>>,
    pub referenced_checksums: Vec<u8>,
    pub base_dir: Vec<u8>,
    pub base_paks: i32,
    pub mission_dir: Option<Vec<u8>>,
    pub mission_paks: i32,
    pub current_game_dir: Vec<u8>,
    /// `FS_ReferencedPakPureChecksums` inputs (files.c:3979): cgame/ui
    /// pak pure checksums, general referenced pure checksums, and the
    /// map checksum feed. The report text is judged against these.
    pub cgame_pure_checksum: Option<i32>,
    pub ui_pure_checksum: Option<i32>,
    pub general_pure_checksums: Vec<i32>,
    pub checksum_feed: i32,
    pub server_id: i32,
    pub referenced_pure_report: Vec<u8>,
    /// FS_ComparePaks outputs supplied by host filesystem facts:
    /// missing-files warning text and `@remote@local...` list.
    pub missing_files: Vec<u8>,
    pub download_list: Vec<u8>,
    /// FS_CompareZipChecksum for the just-finished download.
    pub download_checksum_ok: bool,
    /// Whether the host could create the current download temp file.
    pub download_create_ok: bool,
    /// Whether the host could open the demo file for writing.
    pub demo_open_ok: bool,
}

impl Default for PakFacts {
    fn default() -> Self {
        Self {
            referenced_names: Vec::new(),
            referenced_checksums: Vec::new(),
            base_dir: Vec::new(),
            base_paks: 0,
            mission_dir: None,
            mission_paks: 0,
            current_game_dir: Vec::new(),
            cgame_pure_checksum: None,
            ui_pure_checksum: None,
            general_pure_checksums: Vec::new(),
            checksum_feed: 0,
            server_id: 0,
            referenced_pure_report: Vec::new(),
            missing_files: Vec::new(),
            download_list: Vec::new(),
            download_checksum_ok: true,
            download_create_ok: true,
            demo_open_ok: true,
        }
    }
}

/// Why client pak facts do not prove a pure report.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PakJudgment {
    Ok,
    MissingGamePak,
    NameChecksumCountMismatch,
    BadBaseIdentity,
    BadMissionIdentity,
    ReportMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PingRequest {
    pub endpoint: EndpointFacts,
    pub start_ms: i32,
    pub time_ms: i32,
    pub info: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusRequest {
    pub endpoint: EndpointId,
    pub facts: Option<EndpointFacts>,
    pub start_ms: i32,
    pub time_ms: i32,
    pub pending: bool,
    pub retrieved: bool,
    pub print: bool,
    pub text: Vec<u8>,
}

/// Client domain core. M6 fills bodies behind these signatures;
/// executors flag signature defects with evidence instead of contorting.
#[derive(Clone, Debug, Default)]
pub struct ClientCore {
    pub state: SessionState,
    pub settings: ClientSettings,
    pub server: Option<EndpointId>,
    pub challenge: i32,
    pub qport: i32,
    pub configstrings: Vec<Vec<u8>>,
    /// Bumped on every product mutation of `configstrings` so the
    /// host mirror check is O(1) instead of a full table compare
    /// per trap answer. Direct assignment in tests bypasses it;
    /// product code must bump when it writes the table.
    pub configstrings_generation: u64,
    pub reliable_out: Vec<(i32, Vec<u8>)>,
    pub reliable_in_sequence: i32,
    pub download: DownloadState,
    pub demo: DemoState,
    pub local_servers: Vec<BrowserEntry>,
    pub global_servers: Vec<BrowserEntry>,
    pub global_overflow: Vec<EndpointFacts>,
    pub favorite_servers: Vec<BrowserEntry>,
    /// `cls.numglobalservers`: -1 means a global request is awaiting
    /// its first response (cl_main.c:4302, 2528).
    pub num_global_servers: i32,
    /// Bumped on every product mutation of the browser server lists
    /// so host mirror checks are O(1) instead of scanning all three
    /// lists on every trap answer.
    pub browser_generation: u64,
    pub ping_update_source: Option<BrowserList>,
    pub input: InputState,
    pub snapshots: Vec<SnapshotSummary>,
    pub last_packet_ms: i32,
    pub server_time_ms: i32,
    // M6.1 session state.
    pub server_facts: Option<EndpointFacts>,
    pub connect_time_ms: i32,
    pub connect_packet_count: i32,
    pub compat: bool,
    pub server_message: Vec<u8>,
    pub motd: Vec<u8>,
    pub timeout_count: i32,
    pub ping_requests: Vec<PingRequest>,
    pub status_requests: Vec<StatusRequest>,
    pub status_text: Vec<u8>,
    pub pure_server: bool,
    pub authorize_resolved: bool,
    pub motd_resolved: bool,
    pub reconnect_args: Vec<u8>,
    pub reconnect_facts: Option<EndpointFacts>,
    pub fresh_client_challenge: i32,
    pub reliable_sequence: i32,
    pub reliable_acknowledge: i32,
    pub server_id: i32,
    pub server_message_sequence: i32,
    pub server_command_sequence: i32,
    pub server_commands: Vec<Vec<u8>>,
    pub outgoing: Sending,
    pub last_pak_judgment: Option<PakJudgment>,
    pub pure_report_sent_for: Option<i32>,
    // M6.2 parse/download/demo state.
    pub incoming: Receiving,
    pub client_num: i32,
    pub checksum_feed: i32,
    pub entity_baselines: Vec<EntityState>,
    pub snapshot_ring: Vec<Snapshot>,
    pub snap: Snapshot,
    /// Bumped on every product mutation of `snap` so host mirror
    /// checks are O(1) instead of serializing the snapshot payload
    /// on every trap answer.
    pub snap_generation: u64,
    pub new_snapshots: bool,
    pub parse_entities_num: i32,
    pub last_executed_server_command: i32,
    pub big_configstring: Vec<u8>,
    pub cheat_server: bool,
    pub sv_allow_download: i32,
    pub sv_dl_url: Vec<u8>,
    pub mapname: Vec<u8>,
    pub systeminfo: Vec<u8>,
    pub serverinfo: Vec<u8>,
    pub download_list: Vec<u8>,
    pub download_name: Vec<u8>,
    pub download_temp_name: Vec<u8>,
    pub download_block: i32,
    pub download_count: i32,
    pub download_size: i32,
    pub download_restart: bool,
    pub download_open: bool,
    pub demo_name: Vec<u8>,
    pub demo_file: Vec<u8>,
    pub demo_waiting: bool,
    pub demo_playing: bool,
    pub demo_recording: bool,
    pub sp_demo_recording: bool,
    pub first_demo_frame_skipped: bool,
    pub demo_buffer: Vec<u8>,
    pub timedemo: Timedemo,
    pub out_packets: Vec<(i32, i32)>,
    pub realtime_ms: i32,
    // M6.3 command ring / packet pacing / prediction timing.
    pub cmds: Vec<UserCmd>,
    pub cmd_number: i32,
    pub out_packet_info: Vec<OutPacket>,
    pub last_packet_sent_ms: i32,
    pub prediction: PredictionTiming,
    // M6.4 cgame/screen state.
    pub cgame: CgameState,
    pub parse_entities: Vec<EntityState>,
    pub command_argv: Vec<Vec<u8>>,
    pub glconfig: Vec<u8>,
    // M6.5 frame/lifecycle state.
    pub lifecycle: Lifecycle,
    pub defer_download_init: bool,
    /// E4.5 queued voice packet for next write_packet.
    pub outgoing_voice: Option<OutgoingVoice>,
}

impl ClientCore {
    pub fn new(settings: ClientSettings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    fn console(effects: &mut Vec<Effect>, line: Vec<u8>, developer: bool) {
        effects.push(Effect::Console { line, developer });
    }
    fn send(effects: &mut Vec<Effect>, to: Destination, bytes: Vec<u8>) {
        effects.push(Effect::Send { to, bytes });
    }
    fn oob(text: &[u8]) -> Vec<u8> {
        let mut out = alloc::vec![0xff, 0xff, 0xff, 0xff];
        out.extend_from_slice(text);
        out
    }
    fn done(effects: Vec<Effect>) -> Effects {
        Effects {
            effects,
            step: Some(Step::Done),
        }
    }

    /// M6.1 connect entry with endpoint facts (host resolves first).
    /// C: CL_Connect_f (cl_main.c:1709) then CL_CheckForResend fires
    /// immediately because connectTime is -99999.
    pub fn connect_to(&mut self, facts: EndpointFacts, now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        // CL_Connect_f order (cl_main.c:1742-1754): MOTD request,
        // clear server message, full CL_Disconnect(qtrue) legs.
        if self.settings.motd_enabled {
            effects.extend(self.request_motd().effects);
        }
        self.server_message.clear();
        if self.lifecycle.running {
            effects.extend(self.drop_to_menu(true).effects);
        } else if self.state != SessionState::Disconnected {
            effects.extend(self.disconnect(b"connect").effects);
        }
        // Host saved full connect args (with -4/-6) before
        // resolve; only fall back to the server name when the
        // domain entry is used directly.
        if self.reconnect_args.is_empty() {
            self.reconnect_args = if self.settings.server_name.is_empty() {
                facts.display.clone()
            } else {
                self.settings.server_name.clone()
            };
        }
        self.reconnect_facts = Some(facts.clone());
        let name = if self.settings.server_name.is_empty() {
            facts.display.clone()
        } else {
            self.settings.server_name.clone()
        };
        let mut line = name;
        line.extend_from_slice(b" resolved to ");
        line.extend_from_slice(&facts.display);
        line.push(b'\n');
        Self::console(&mut effects, line, false);
        self.server = Some(facts.id);
        let local = facts.locality == Locality::Local;
        self.server_facts = Some(facts);
        self.compat = false;
        self.reliable_out.clear();
        self.reliable_sequence = 0;
        self.reliable_acknowledge = 0;
        self.server_id = 0;
        self.server_message_sequence = 0;
        self.server_command_sequence = 0;
        self.server_commands.clear();
        self.outgoing = Sending::new();
        self.incoming = Receiving::default();
        self.clear_parse_state();
        self.demo_playing = false;
        self.demo_recording = false;
        self.download_list.clear();
        self.download_name.clear();
        self.download_temp_name.clear();
        self.pure_server = false;
        self.pure_report_sent_for = None;
        self.connect_packet_count = 0;
        self.connect_time_ms = -99_999;
        self.last_packet_ms = now_ms;
        self.timeout_count = 0;
        if local {
            self.state = SessionState::Challenging;
            self.challenge = 0;
        } else {
            self.state = SessionState::Connecting;
            self.challenge = self.settings.client_challenge;
        }
        effects.extend(self.check_for_resend(now_ms).effects);
        Self::done(effects)
    }

    pub fn connect(&mut self, server: EndpointId, now_ms: i32) -> Effects {
        self.connect_to(
            EndpointFacts {
                id: server,
                display: Vec::new(),
                locality: Locality::Unknown,
                ip: None,
            },
            now_ms,
        )
    }

    /// CL_Reconnect_f re-runs `connect <saved args>` (cl_main.c:1694):
    /// disconnect/clear first, then a fresh client challenge drawn by
    /// the host (domain code has no rand/clock of its own).
    pub fn reconnect(&mut self, now_ms: i32, fresh_client_challenge: i32) -> Effects {
        let Some(facts) = self
            .reconnect_facts
            .clone()
            .or_else(|| self.server_facts.clone())
        else {
            return Self::done(Vec::new());
        };
        self.settings.client_challenge = fresh_client_challenge;
        self.fresh_client_challenge = fresh_client_challenge;
        self.connect_to(facts, now_ms)
    }

    fn request_authorization(&mut self, effects: &mut Vec<Effect>) {
        if self.settings.standalone {
            return;
        }
        // CL_RequestAuthorization resolves once and caches success;
        // failure prints and retries next challenge (cl_main.c:1612).
        let facts = self.settings.authorize_facts.clone();
        if !self.authorize_resolved {
            let mut line = b"Resolving ".to_vec();
            line.extend_from_slice(&self.settings.authorize_name);
            line.push(b'\n');
            Self::console(effects, line, false);
            match &facts {
                Some(facts) => {
                    let mut line = self.settings.authorize_name.clone();
                    line.extend_from_slice(b" resolved to ");
                    line.extend_from_slice(&facts.display);
                    line.push(b'\n');
                    Self::console(effects, line, false);
                    self.authorize_resolved = true;
                    self.settings.authorize_endpoint = Some(facts.id);
                }
                None => {
                    Self::console(effects, b"Couldn't resolve address\n".to_vec(), false);
                    return;
                }
            }
        }
        let Some(endpoint) = self.settings.authorize_endpoint else {
            return;
        };
        // First 32 bytes, then alphanumeric filter (cl_main.c:1633).
        let key: Vec<u8> = self
            .settings
            .cdkey
            .iter()
            .take(32)
            .copied()
            .filter(|b| b.is_ascii_alphanumeric())
            .collect();
        let mut text = format!("getKeyAuthorize {} ", self.settings.anonymous).into_bytes();
        text.extend_from_slice(&key);
        Self::send(effects, Destination::Endpoint(endpoint), Self::oob(&text));
    }

    pub fn request_motd(&mut self) -> Effects {
        let mut effects = Vec::new();
        if !self.settings.motd_enabled {
            return Self::done(effects);
        }
        // CL_RequestMotd resolves on every request and prints the
        // outcome (cl_main.c:1543); failure sends nothing.
        let mut line = b"Resolving ".to_vec();
        line.extend_from_slice(&self.settings.motd_name);
        line.push(b'\n');
        Self::console(&mut effects, line, false);
        let Some(facts) = self.settings.motd_facts.clone() else {
            Self::console(&mut effects, b"Couldn't resolve address\n".to_vec(), false);
            return Self::done(effects);
        };
        let mut line = self.settings.motd_name.clone();
        line.extend_from_slice(b" resolved to ");
        line.extend_from_slice(&facts.display);
        line.push(b'\n');
        Self::console(&mut effects, line, false);
        self.motd_resolved = true;
        self.settings.motd_endpoint = Some(facts.id);
        let mut info = Vec::new();
        let _ = netcode::info::set(&mut info, b"challenge", &self.settings.motd_challenge);
        let _ = netcode::info::set(&mut info, b"renderer", &self.settings.renderer);
        let _ = netcode::info::set(&mut info, b"version", &self.settings.version);
        let mut text = b"getmotd \"".to_vec();
        text.extend_from_slice(&info);
        text.extend_from_slice(b"\"\n");
        Self::send(
            &mut effects,
            Destination::Endpoint(facts.id),
            Self::oob(&text),
        );
        Self::done(effects)
    }

    /// CL_CheckForResend (cl_main.c:2387), RETRANSMIT_TIMEOUT 3000.
    pub fn check_for_resend(&mut self, now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        if self.state == SessionState::Demo {
            return Self::done(effects);
        }
        if !matches!(
            self.state,
            SessionState::Connecting | SessionState::Challenging
        ) {
            return Self::done(effects);
        }
        if now_ms.wrapping_sub(self.connect_time_ms) < 3000 {
            return Self::done(effects);
        }
        let Some(server) = self.server else {
            return Self::done(effects);
        };
        self.connect_time_ms = now_ms;
        self.connect_packet_count += 1;
        match self.state {
            SessionState::Connecting => {
                let authorize = self.server_facts.as_ref().is_some_and(|f| {
                    matches!(f.ip, Some(IpFacts::V4 { .. })) && f.locality != Locality::Lan
                });
                if authorize {
                    self.request_authorization(&mut effects);
                }
                let mut text = format!("getchallenge {} ", self.challenge).into_bytes();
                text.extend_from_slice(&self.settings.gamename);
                Self::send(
                    &mut effects,
                    Destination::Endpoint(server),
                    Self::oob(&text),
                );
            }
            SessionState::Challenging => {
                let mut info = self.settings.userinfo.clone();
                if info.is_empty() {
                    let _ = netcode::info::set(
                        &mut info,
                        b"rate",
                        format!("{}", self.settings.rate).as_bytes(),
                    );
                    let _ = netcode::info::set(
                        &mut info,
                        b"snaps",
                        format!("{}", self.settings.snaps).as_bytes(),
                    );
                }
                let protocol = if self.compat && self.settings.legacy_protocol > 0 {
                    self.settings.legacy_protocol
                } else {
                    self.settings.protocol
                };
                let _ =
                    netcode::info::set(&mut info, b"protocol", format!("{protocol}").as_bytes());
                let _ = netcode::info::set(
                    &mut info,
                    b"qport",
                    format!("{}", self.settings.qport).as_bytes(),
                );
                let _ = netcode::info::set(
                    &mut info,
                    b"challenge",
                    format!("{}", self.challenge).as_bytes(),
                );
                // NET_OutOfBandData squeezes past offset 12
                // (net_chan.c:510): marker and `connect ` stay raw,
                // only the quoted userinfo is Huffman-packed. The
                // server decompresses past the same twelve bytes.
                let mut data = b"\"".to_vec();
                data.extend_from_slice(&info);
                data.push(b'"');
                let mut packet = alloc::vec![0xff, 0xff, 0xff, 0xff];
                packet.extend_from_slice(b"connect ");
                packet.extend_from_slice(&netcode::packet::pack(&data));
                Self::send(&mut effects, Destination::Endpoint(server), packet);
            }
            _ => {}
        }
        Self::done(effects)
    }

    /// CL_AddReliableCommand (cl_main.c:583): sequence first, ring
    /// slot is sequence & 63; overflow is an Error effect, never a
    /// longjmp. Disconnect gets the one extra slot C allows.
    pub fn add_reliable_command(&mut self, cmd: &[u8], is_disconnect: bool) -> Effects {
        let unacknowledged = self.reliable_sequence - self.reliable_acknowledge;
        if (is_disconnect && unacknowledged > 64) || (!is_disconnect && unacknowledged >= 64) {
            return Effects {
                effects: alloc::vec![Effect::Error {
                    code: 1,
                    reason: b"Client command overflow".to_vec(),
                }],
                step: Some(Step::Done),
            };
        }
        self.reliable_sequence += 1;
        let sequence = self.reliable_sequence;
        let text = cmd[..cmd.len().min(1023)].to_vec();
        if let Some(slot) = self
            .reliable_out
            .iter_mut()
            .find(|(seq, _)| seq & 63 == sequence & 63)
        {
            *slot = (sequence, text);
        } else {
            self.reliable_out.push((sequence, text));
        }
        Self::done(Vec::new())
    }

    /// Queue one encoded voice packet for the next
    /// write_packet, replacing any unsent packet as C
    /// outgoing data size gating did.
    pub fn queue_voice(&mut self, packet: OutgoingVoice) {
        self.outgoing_voice = Some(packet);
    }

    /// CL_WritePacket (cl_input.c:743): header longs, unacknowledged
    /// reliable commands piggybacked, then clc_move/clc_moveNoDelta
    /// with packetdup usercmds delta-encoded under the checksum-feed
    /// key. CL_Netchan_Transmit (cl_net_chan.c:152-160) appends
    /// clc_EOF after the move (and after a moveless packet), before
    /// any legacy encode and channel sequencing.
    pub fn write_packet(&mut self) -> Effects {
        let mut effects = Vec::new();
        let Some(server) = self.server else {
            return Self::done(effects);
        };
        // CA_CINEMATIC gate (cl_input.c:754).
        if self.demo_playing || self.cgame.cinematic {
            return Self::done(effects);
        }
        let (count, overflow) = self.packet_usercmd_count();
        if overflow {
            Self::console(&mut effects, b"MAX_PACKET_USERCMDS\n".to_vec(), false);
        }
        if count >= 1 && self.settings.show_send {
            Self::console(&mut effects, format!("({count})").into_bytes(), false);
        }
        let cmds: Vec<UserCmd> = if count >= 1 {
            (0..count)
                .map(|i| self.cmd_at(self.cmd_number - count + i + 1))
                .collect()
        } else {
            Vec::new()
        };
        let last_cmd = cmds.last().copied().unwrap_or(UserCmd {
            server_time_ms: self.server_time_ms,
            ..UserCmd::default()
        });
        let acked_command = self
            .server_commands
            .get((self.server_command_sequence & 63) as usize)
            .cloned()
            .unwrap_or_default();
        let key = self.checksum_feed
            ^ self.server_message_sequence
            ^ netcode::command::text_key(&acked_command);
        let no_delta = self.settings.no_delta
            || !self.snap.summary.valid
            || self.demo_waiting
            || self.server_message_sequence != self.snap.summary.message_num;
        let mut buffer = alloc::vec![0u8; 16384];
        let size = {
            let mut writer = Writer {
                data: &mut buffer,
                framing: Framing::Compressed,
                bit: 0,
                size: 0,
                overflowed: false,
            };
            writer.put(self.server_id as u32, 32);
            writer.put(self.server_message_sequence as u32, 32);
            writer.put(self.server_command_sequence as u32, 32);
            for sequence in self.reliable_acknowledge + 1..=self.reliable_sequence {
                if let Some((_, text)) = self.reliable_out.iter().find(|(seq, _)| *seq == sequence)
                {
                    writer.put(4, 8); // clc_clientCommand
                    writer.put(sequence as u32, 32);
                    writer.text(text);
                }
            }
            // E4.5 clc_voipOpus leg (cl_input.c USE_VOIP):
            // spatial flag or any target sends; no targets
            // silently discards. Demo fake-message leg is
            // host settlement of the same packet value.
            if let Some(voice) = self.outgoing_voice.take() {
                let has_target = voice.flags & 0x01 != 0 || voice.targets.iter().any(|b| *b != 0);
                if has_target && !voice.data.is_empty() {
                    writer.put(7, 8); // clc_voipOpus
                    writer.put(voice.generation as u32, 8);
                    writer.put(voice.sequence as u32, 32);
                    writer.put(voice.frames as u32, 8);
                    for byte in voice.targets {
                        writer.put(u32::from(byte), 8);
                    }
                    writer.put(voice.flags as u32, 8);
                    writer.put(voice.data.len() as u32, 16);
                    for byte in &voice.data {
                        writer.put(u32::from(*byte), 8);
                    }
                }
            }
            if count >= 1 {
                writer.put(if no_delta { 3 } else { 2 }, 8);
                writer.put(count as u32, 8);
                let mut old = abi::UserCmd::default();
                for cmd in &cmds {
                    let wire = abi::UserCmd {
                        server_time: cmd.server_time_ms,
                        angles: cmd.angles,
                        buttons: cmd.buttons as i32,
                        weapon: cmd.weapon,
                        forward: cmd.forward,
                        right: cmd.right,
                        up: cmd.up,
                    };
                    netcode::command::write(&mut writer, key, &old, &wire);
                    old = wire;
                }
            }
            writer.put(5, 8); // clc_EOF (cl_net_chan.c:153)
            writer.size
        };
        buffer.truncate(size);
        if self.compat && buffer.len() > 12 {
            // CL_Netchan_Encode (cl_net_chan.c:44).
            let acked = self
                .server_commands
                .get((self.server_command_sequence & 63) as usize)
                .cloned()
                .unwrap_or_default();
            let mut key = (self.challenge ^ self.server_id ^ self.server_message_sequence) as u8;
            let mut index = 0usize;
            for (i, slot) in buffer.iter_mut().enumerate().skip(12) {
                if index >= acked.len() {
                    index = 0;
                }
                let byte = acked.get(index).copied().unwrap_or(0);
                let shown = if byte > 127 || byte == b'%' {
                    b'.'
                } else {
                    byte
                };
                key ^= shown << (i & 1);
                index += 1;
                *slot ^= key;
            }
        }
        if self.settings.show_send {
            Self::console(
                &mut effects,
                format!("{} ", buffer.len()).into_bytes(),
                false,
            );
        }
        self.record_out_packet(last_cmd);
        let link = Link {
            client: true,
            port: self.settings.qport,
            challenge: self.challenge,
            checksummed: !self.compat,
        };
        let mut held = alloc::vec![0u8; 16384];
        let first = self.outgoing.emit(&link, &buffer, &mut held);
        Self::send(&mut effects, Destination::Endpoint(server), first.bytes);
        while self.outgoing.unfinished {
            let fragment = self.outgoing.next_fragment(&link, &held);
            Self::send(&mut effects, Destination::Endpoint(server), fragment.bytes);
        }
        Self::done(effects)
    }

    /// CL_Disconnect (cl_main.c:1393): when connected, queue the
    /// reliable "disconnect" and write the packet three times
    /// (cl_main.c:1455), then clear the connection. Retained
    /// menu/cinematic/sound/AVI/VoIP calls are host requests (M6.5).
    pub fn disconnect(&mut self, _reason: &[u8]) -> Effects {
        let mut effects = Vec::new();
        if matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        ) {
            effects.extend(self.add_reliable_command(b"disconnect", true).effects);
            for _ in 0..3 {
                effects.extend(self.write_packet().effects);
            }
        }
        self.state = SessionState::Disconnected;
        self.server = None;
        self.server_facts = None;
        self.challenge = 0;
        self.compat = false;
        self.download = DownloadState::Idle;
        self.demo = DemoState::None;
        self.pure_server = false;
        self.pure_report_sent_for = None;
        self.clear_parse_state();
        self.incoming = Receiving::default();
        self.demo_playing = false;
        self.demo_recording = false;
        self.download_list.clear();
        self.download_name.clear();
        self.download_temp_name.clear();
        self.reliable_out.clear();
        self.reliable_sequence = 0;
        self.reliable_acknowledge = 0;
        self.reliable_in_sequence = 0;
        self.server_id = 0;
        self.server_message_sequence = 0;
        self.server_command_sequence = 0;
        self.server_commands.clear();
        self.outgoing = Sending::new();
        self.connect_packet_count = 0;
        Self::done(effects)
    }

    /// CL_CheckTimeout (cl_main.c:2912): >5 frames past timeout.
    pub fn check_timeout(&mut self, now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        let connected = matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        );
        if connected
            && !self.settings.paused
            && now_ms.wrapping_sub(self.last_packet_ms) > self.settings.timeout_ms
        {
            self.timeout_count += 1;
            if self.timeout_count > 5 {
                Self::console(
                    &mut effects,
                    b"\nServer connection timed out.\n".to_vec(),
                    false,
                );
                // CL_CheckTimeout calls CL_Disconnect(qtrue)
                // (cl_main.c:2912): full head/tail legs.
                if self.lifecycle.running {
                    effects.extend(self.drop_to_menu(true).effects);
                } else {
                    effects.extend(self.disconnect(b"timeout").effects);
                }
            }
        } else {
            self.timeout_count = 0;
        }
        Self::done(effects)
    }

    /// CL_Rcon_f (cl_main.c:1866).
    pub fn rcon(&mut self, command: &[u8]) -> Effects {
        let mut effects = Vec::new();
        if self.settings.rcon_password.is_empty() {
            Self::console(
                &mut effects,
                b"You must set 'rconpassword' before\nissuing an rcon command.\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        let connected = matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        );
        // C: connected sends to the server; otherwise resolves
        // rconAddress (host supplies that endpoint in
        // rcon_endpoint for this call) and records the target in
        // cls.rconAddress for print/echo acceptance. Empty
        // rconAddress prints must-connect even if a previous
        // rcon target exists (cl_main.c:1895-1908).
        let target = if connected {
            // Demo playback: C sends to the (bad/zero) netchan
            // remote address and records it, no must-connect
            // print (cl_main.c:1895-1908).
            self.server.or(if self.demo_playing {
                Some(EndpointId(0))
            } else {
                None
            })
        } else if self.settings.rcon_address.is_empty() {
            None
        } else {
            self.settings.rcon_endpoint
        };
        let Some(target) = target else {
            Self::console(&mut effects,
                b"You must either be connected,\nor set the 'rconAddress' cvar\nto issue rcon commands\n".to_vec(), false);
            return Self::done(effects);
        };
        let mut text = b"rcon ".to_vec();
        text.extend_from_slice(&self.settings.rcon_password);
        text.push(b' ');
        text.extend_from_slice(command);
        let mut packet = Self::oob(&text);
        packet.push(0);
        Self::send(&mut effects, Destination::Endpoint(target), packet);
        // cls.rconAddress = to (cl_main.c:1908): last rcon target,
        // the print/echo acceptance identity.
        self.settings.rcon_endpoint = Some(target);
        Self::done(effects)
    }

    fn free_ping_slot(&mut self, now_ms: i32) -> usize {
        // CL_GetFreePing (cl_main.c:4440): reuse a slot not awaiting a
        // fresh response, else the oldest.
        for (i, ping) in self.ping_requests.iter().enumerate() {
            let waiting = ping.time_ms == 0 && now_ms.wrapping_sub(ping.start_ms) < 500;
            let unqueried = ping.time_ms != 0 && ping.time_ms < 500;
            if !waiting && !unqueried {
                return i;
            }
        }
        if self.ping_requests.len() < 32 {
            return self.ping_requests.len();
        }
        self.ping_requests
            .iter()
            .enumerate()
            .max_by_key(|(_, ping)| now_ms.wrapping_sub(ping.start_ms))
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn queue_ping(&mut self, facts: EndpointFacts, now_ms: i32, effects: &mut Vec<Effect>) {
        let slot = self.free_ping_slot(now_ms);
        let request = PingRequest {
            endpoint: facts.clone(),
            start_ms: now_ms,
            time_ms: 0,
            info: Vec::new(),
        };
        if slot < self.ping_requests.len() {
            self.ping_requests[slot] = request;
        } else {
            self.ping_requests.push(request);
        }
        self.set_server_info_by_address(&facts, None, 0);
        Self::send(
            effects,
            Destination::Endpoint(facts.id),
            Self::oob(b"getinfo xxx"),
        );
    }

    /// CL_Ping_f (cl_main.c:4497), host-resolved endpoint facts.
    pub fn ping(&mut self, facts: EndpointFacts, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        self.queue_ping(facts, now_ms, &mut effects);
        Self::done(effects)
    }

    fn status_slot(&mut self, endpoint: EndpointId) -> usize {
        // CL_GetServerStatus (cl_main.c:4011): matching, then
        // retrieved, then oldest; capacity 16.
        if let Some(i) = self
            .status_requests
            .iter()
            .position(|r| r.endpoint == endpoint)
        {
            return i;
        }
        if let Some(i) = self.status_requests.iter().position(|r| r.retrieved) {
            return i;
        }
        if self.status_requests.len() < 16 {
            return self.status_requests.len();
        }
        self.status_requests
            .iter()
            .enumerate()
            .min_by_key(|(_, r)| r.start_ms)
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    /// CL_ServerStatus_f (cl_main.c:4651): send first, then record a
    /// printing pending request in the status ring.
    pub fn request_status(&mut self, endpoint: EndpointId, now_ms: i32) -> Effects {
        self.request_status_facts(
            EndpointFacts {
                id: endpoint,
                display: Vec::new(),
                locality: Locality::Unknown,
                ip: None,
            },
            now_ms,
        )
    }

    pub fn request_status_facts(&mut self, facts: EndpointFacts, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        Self::send(
            &mut effects,
            Destination::Endpoint(facts.id),
            Self::oob(b"getstatus"),
        );
        let slot = self.status_slot(facts.id);
        let request = StatusRequest {
            endpoint: facts.id,
            facts: Some(facts),
            start_ms: now_ms,
            time_ms: 0,
            pending: true,
            retrieved: false,
            print: true,
            text: Vec::new(),
        };
        if slot < self.status_requests.len() {
            self.status_requests[slot] = request;
        } else {
            self.status_requests.push(request);
        }
        Self::done(effects)
    }

    /// CL_ServerStatus polling half (cl_main.c:4043): retrieved text,
    /// or a resend after cl_serverStatusResendTime with print off.
    pub fn poll_status(&mut self, facts: EndpointFacts, now_ms: i32) -> (bool, Vec<u8>, Effects) {
        let mut effects = Vec::new();
        let slot = self.status_slot(facts.id);
        if slot >= self.status_requests.len() {
            self.status_requests.push(StatusRequest {
                endpoint: facts.id,
                facts: Some(facts.clone()),
                start_ms: now_ms,
                time_ms: 0,
                pending: true,
                retrieved: false,
                print: false,
                text: Vec::new(),
            });
            Self::send(
                &mut effects,
                Destination::Endpoint(facts.id),
                Self::oob(b"getstatus"),
            );
            return (false, Vec::new(), Self::done(effects));
        }
        let request = &mut self.status_requests[slot];
        if request.endpoint == facts.id {
            if !request.pending {
                let text = request.text.clone();
                request.retrieved = true;
                request.start_ms = 0;
                return (true, text, Self::done(effects));
            }
            if request.start_ms < now_ms.wrapping_sub(self.settings.server_status_resend_ms) {
                request.print = false;
                request.pending = true;
                request.retrieved = false;
                request.time_ms = 0;
                request.start_ms = now_ms;
                Self::send(
                    &mut effects,
                    Destination::Endpoint(facts.id),
                    Self::oob(b"getstatus"),
                );
            }
        } else if request.retrieved {
            *request = StatusRequest {
                endpoint: facts.id,
                facts: Some(facts.clone()),
                start_ms: now_ms,
                time_ms: 0,
                pending: true,
                retrieved: false,
                print: false,
                text: Vec::new(),
            };
            Self::send(
                &mut effects,
                Destination::Endpoint(facts.id),
                Self::oob(b"getstatus"),
            );
        }
        (false, Vec::new(), Self::done(effects))
    }

    /// Expected `FS_ReferencedPakPureChecksums` report
    /// (files.c:3979): cgame, ui, `@`, general checksums, then
    /// feed ^ general... ^ count.
    pub fn expected_pure_report(paks: &PakFacts) -> Option<Vec<u8>> {
        let cgame = paks.cgame_pure_checksum?;
        let ui = paks.ui_pure_checksum?;
        let mut report = format!("{cgame} {ui} @").into_bytes();
        let mut folded = paks.checksum_feed;
        for sum in &paks.general_pure_checksums {
            report.extend_from_slice(format!(" {sum}").as_bytes());
            folded ^= sum;
        }
        folded ^= paks.general_pure_checksums.len() as i32;
        report.extend_from_slice(format!(" {folded} ").as_bytes());
        Some(report)
    }

    /// Real PakFacts judgment: names and checksum tokens stay
    /// separate and equal in count, base/mission identity is the
    /// supplied build identity (never current-dir substitution), and
    /// the referenced pure report matches its inputs exactly.
    pub fn judge_pak_facts(&self, paks: &PakFacts) -> PakJudgment {
        if paks.cgame_pure_checksum.is_none() || paks.ui_pure_checksum.is_none() {
            return PakJudgment::MissingGamePak;
        }
        let checksum_tokens = paks
            .referenced_checksums
            .split(|b| *b <= b' ')
            .filter(|t| !t.is_empty())
            .count();
        if checksum_tokens != paks.referenced_names.len() {
            return PakJudgment::NameChecksumCountMismatch;
        }
        if paks.base_dir.is_empty() || paks.base_paks <= 0 {
            return PakJudgment::BadBaseIdentity;
        }
        match (&paks.mission_dir, paks.mission_paks) {
            (Some(dir), count) if !dir.is_empty() && count > 0 => {}
            (None, 0) => {}
            _ => return PakJudgment::BadMissionIdentity,
        }
        let Some(expected) = Self::expected_pure_report(paks) else {
            return PakJudgment::MissingGamePak;
        };
        let normalize = |text: &[u8]| -> Vec<Vec<u8>> {
            text.split(|b| *b <= b' ')
                .filter(|t| !t.is_empty())
                .map(|t| t.to_vec())
                .collect()
        };
        if normalize(&paks.referenced_pure_report) != normalize(&expected) {
            return PakJudgment::ReportMismatch;
        }
        PakJudgment::Ok
    }

    pub fn pure_facts_ok(&self, paks: &PakFacts) -> bool {
        self.judge_pak_facts(paks) == PakJudgment::Ok
    }

    /// CL_SendPureChecksums (cl_main.c:1914): always queue
    /// `cp <serverId> <referenced pure report>`. C client never
    /// self-judges or disconnects here; the server judges the
    /// report. Judgment is recorded for checks/diagnostics only.
    pub fn send_pure_checksums(&mut self, paks: &PakFacts) -> Effects {
        let judgment = self.judge_pak_facts(paks);
        self.last_pak_judgment = Some(judgment);
        let mut cmd = format!("cp {} ", paks.server_id).into_bytes();
        cmd.extend_from_slice(&paks.referenced_pure_report);
        let mut effects = self.add_reliable_command(&cmd, false);
        self.pure_report_sent_for = Some(paks.server_id);
        effects.step = Some(Step::Done);
        effects
    }

    fn browser_list_mut(&mut self, list: BrowserList) -> &mut Vec<BrowserEntry> {
        match list {
            BrowserList::Local => &mut self.local_servers,
            BrowserList::Global => &mut self.global_servers,
            BrowserList::Favorites => &mut self.favorite_servers,
        }
    }

    fn set_server_info(entry: &mut BrowserEntry, info: Option<&[u8]>, ping: i32) {
        if let Some(info) = info {
            let number = |key: &[u8]| -> i32 {
                core::str::from_utf8(netcode::info::value(info, key))
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(0)
            };
            let text = |key: &[u8], limit: usize| -> Vec<u8> {
                let value = netcode::info::value(info, key);
                value[..value.len().min(limit - 1)].to_vec()
            };
            entry.clients = number(b"clients");
            entry.hostname = text(b"hostname", 80);
            entry.mapname = text(b"mapname", 32);
            entry.max_clients = number(b"sv_maxclients");
            entry.game = text(b"game", 32);
            entry.game_type = number(b"gametype");
            entry.net_type = number(b"nettype");
            entry.min_ping = number(b"minping");
            entry.max_ping = number(b"maxping");
            entry.punkbuster = number(b"punkbuster");
            entry.human_players = number(b"g_humanplayers");
            entry.need_pass = number(b"g_needpass");
        }
        entry.ping_ms = ping;
    }

    fn set_server_info_by_address(&mut self, from: &EndpointFacts, info: Option<&[u8]>, ping: i32) {
        let mut changed = false;
        for list in [
            BrowserList::Local,
            BrowserList::Global,
            BrowserList::Favorites,
        ] {
            for entry in self.browser_list_mut(list).iter_mut() {
                if same_endpoint(&entry.endpoint, from) {
                    Self::set_server_info(entry, info, ping);
                    changed = true;
                }
            }
        }
        if changed {
            self.browser_generation = self.browser_generation.wrapping_add(1);
        }
    }

    /// CL_LocalServers_f (cl_main.c:4196): clear local list keeping
    /// visible flags, then getinfo twice on broadcast and multicast
    /// for each of NUM_SERVER_PORTS ports from PORT_SERVER.
    pub fn local_servers_scan(&mut self) -> Effects {
        let mut effects = Vec::new();
        Self::console(
            &mut effects,
            b"Scanning for servers on the local network...\n".to_vec(),
            false,
        );
        self.ping_update_source = Some(BrowserList::Local);
        for entry in &mut self.local_servers {
            let visible = entry.visible;
            let endpoint = entry.endpoint.clone();
            *entry = BrowserEntry::new(endpoint);
            entry.visible = visible;
            entry.endpoint.id = EndpointId(0);
            entry.endpoint.ip = None;
            entry.endpoint.display.clear();
        }
        self.browser_generation = self.browser_generation.wrapping_add(1);
        // Slots stay, addresses cleared, visible flags kept; the
        // local count is the nonempty prefix infoResponse fills.
        let message = Self::oob(b"getinfo xxx");
        for _ in 0..2 {
            for port in 27960..27964 {
                Self::send(
                    &mut effects,
                    Destination::Broadcast { port },
                    message.clone(),
                );
                Self::send(
                    &mut effects,
                    Destination::Multicast { port },
                    message.clone(),
                );
            }
        }
        Self::done(effects)
    }

    /// CL_GlobalServers_f (cl_main.c:4244). Host resolves master
    /// names first and passes facts in sv_master order; `None` is a
    /// resolution failure for a nonempty name. Master 0 requests all
    /// configured masters in one call (C queues one command each).
    pub fn global_servers_request(
        &mut self,
        master_num: i32,
        protocol_arg: &[u8],
        keywords: &[&[u8]],
        resolved: &[Option<EndpointFacts>],
    ) -> Effects {
        let mut effects = Vec::new();
        if protocol_arg.is_empty() || !(0..=5).contains(&master_num) {
            Self::console(
                &mut effects,
                b"usage: globalservers <master# 0-5> <protocol> [keywords]\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        if master_num == 0 {
            let mut any = false;
            for i in 1..=5 {
                if self
                    .settings
                    .master_servers
                    .get(i - 1)
                    .is_some_and(|name| !name.is_empty())
                {
                    any = true;
                    let step =
                        self.global_servers_request(i as i32, protocol_arg, keywords, resolved);
                    effects.extend(step.effects);
                }
            }
            if !any {
                Self::console(
                    &mut effects,
                    b"CL_GlobalServers_f: Error: No master server addresses.\n".to_vec(),
                    false,
                );
            }
            return Self::done(effects);
        }
        let index = (master_num - 1) as usize;
        let Some(name) = self.settings.master_servers.get(index).cloned() else {
            Self::console(
                &mut effects,
                b"CL_GlobalServers_f: Error: No master server address given.\n".to_vec(),
                false,
            );
            return Self::done(effects);
        };
        if name.is_empty() {
            Self::console(
                &mut effects,
                b"CL_GlobalServers_f: Error: No master server address given.\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        let Some(Some(master)) = resolved.get(index).cloned() else {
            let mut line =
                b"CL_GlobalServers_f: Error: could not resolve address of master ".to_vec();
            line.extend_from_slice(&name);
            line.push(b'\n');
            Self::console(&mut effects, line, false);
            return Self::done(effects);
        };
        let mut line = b"Requesting servers from ".to_vec();
        line.extend_from_slice(&name);
        line.extend_from_slice(b" (");
        line.extend_from_slice(&master.display);
        line.extend_from_slice(b")...\n");
        Self::console(&mut effects, line, false);
        self.num_global_servers = -1;
        self.browser_generation = self.browser_generation.wrapping_add(1);
        self.ping_update_source = Some(BrowserList::Global);
        let mut command = if matches!(master.ip, Some(IpFacts::V6 { .. })) {
            if self.settings.net_enabled_v4 {
                format!(
                    "getserversExt {} {}",
                    core::str::from_utf8(&self.settings.gamename).unwrap_or(""),
                    core::str::from_utf8(protocol_arg).unwrap_or("")
                )
                .into_bytes()
            } else {
                format!(
                    "getserversExt {} {} ipv6",
                    core::str::from_utf8(&self.settings.gamename).unwrap_or(""),
                    core::str::from_utf8(protocol_arg).unwrap_or("")
                )
                .into_bytes()
            }
        } else if self.settings.gamename.eq_ignore_ascii_case(b"Quake3Arena") {
            let mut command = b"getservers ".to_vec();
            command.extend_from_slice(protocol_arg);
            command
        } else {
            let mut command = b"getservers ".to_vec();
            command.extend_from_slice(&self.settings.gamename);
            command.push(b' ');
            command.extend_from_slice(protocol_arg);
            command
        };
        for keyword in keywords {
            command.push(b' ');
            command.extend_from_slice(keyword);
        }
        Self::send(
            &mut effects,
            Destination::Endpoint(master.id),
            Self::oob(&command),
        );
        Self::done(effects)
    }

    /// Favorites refresh: mark favorites visible and queue visible
    /// pings, the AS_FAVORITES path UI drives (cl_ui.c LAN_*).
    pub fn refresh_favorites(&mut self, now_ms: i32) -> (bool, Effects) {
        if !self.favorite_servers.is_empty() {
            for entry in &mut self.favorite_servers {
                entry.visible = true;
                if entry.ping_ms == 0 {
                    entry.ping_ms = -1;
                }
            }
            self.browser_generation = self.browser_generation.wrapping_add(1);
        }
        self.update_visible_pings(BrowserList::Favorites, now_ms)
    }

    pub fn mark_server_visible(&mut self, list: BrowserList, index: i32, visible: bool) {
        let entries = self.browser_list_mut(list);
        if index == -1 {
            for entry in entries.iter_mut() {
                entry.visible = visible;
            }
        } else if let Some(entry) = entries.get_mut(index as usize) {
            entry.visible = visible;
        }
        self.browser_generation = self.browser_generation.wrapping_add(1);
    }

    pub fn reset_pings(&mut self, list: BrowserList) {
        for entry in self.browser_list_mut(list).iter_mut() {
            entry.ping_ms = -1;
        }
        self.browser_generation = self.browser_generation.wrapping_add(1);
    }

    /// CL_UpdateVisiblePings_f (cl_main.c:4547): queue getinfo for
    /// visible ping==-1 entries up to MAX_PINGREQUESTS, replace
    /// ping==0 global entries from overflow, clear answered pings.
    /// Returns C's status flag plus ordered effects.
    pub fn update_visible_pings(&mut self, list: BrowserList, now_ms: i32) -> (bool, Effects) {
        let mut effects = Vec::new();
        let mut status = false;
        self.ping_update_source = Some(list);
        let mut slots = self.ping_requests.len();
        if slots < 32 {
            let max = match list {
                BrowserList::Local => self.local_servers.len(),
                BrowserList::Global => {
                    if self.num_global_servers < 0 {
                        0
                    } else {
                        (self.num_global_servers as usize).min(self.global_servers.len())
                    }
                }
                BrowserList::Favorites => self.favorite_servers.len(),
            };
            for i in 0..max {
                let (visible, ping, endpoint) = {
                    let entry = &self.browser_list_mut(list)[i];
                    (entry.visible, entry.ping_ms, entry.endpoint.clone())
                };
                if !visible {
                    continue;
                }
                if ping == -1 {
                    if slots >= 32 {
                        break;
                    }
                    if self
                        .ping_requests
                        .iter()
                        .any(|p| same_endpoint(&p.endpoint, &endpoint))
                    {
                        continue;
                    }
                    status = true;
                    // Visible queue uses a free slot directly, not
                    // CL_GetFreePing's reuse rule.
                    self.ping_requests.push(PingRequest {
                        endpoint: endpoint.clone(),
                        start_ms: now_ms,
                        time_ms: 0,
                        info: Vec::new(),
                    });
                    Self::send(
                        &mut effects,
                        Destination::Endpoint(endpoint.id),
                        Self::oob(b"getinfo xxx"),
                    );
                    slots += 1;
                } else if ping == 0
                    && list == BrowserList::Global
                    && let Some(overflow) = self.global_overflow.pop()
                {
                    let visible = self.global_servers[i].visible;
                    self.global_servers[i] = BrowserEntry::new(overflow);
                    self.global_servers[i].visible = visible;
                    self.browser_generation = self.browser_generation.wrapping_add(1);
                }
            }
        }
        if slots > 0 {
            status = true;
        }
        // CL_GetPing timeout/clear pass.
        let max_ping = self.settings.max_ping.max(100);
        let mut clear = Vec::new();
        for (i, ping) in self.ping_requests.iter().enumerate() {
            let time = if ping.time_ms != 0 {
                ping.time_ms
            } else {
                let elapsed = now_ms.wrapping_sub(ping.start_ms);
                if elapsed < max_ping { 0 } else { elapsed }
            };
            if time != 0 {
                clear.push(i);
            }
        }
        for i in clear.into_iter().rev() {
            let ping = self.ping_requests.remove(i);
            self.set_server_info_by_address(&ping.endpoint, Some(&ping.info), ping.time_ms);
            status = true;
        }
        (status, Self::done(effects))
    }

    /// CL_ConnectionlessPacket (cl_main.c:2640) plus browser
    /// info/status, MOTD, echo/print, keyAuthorize, servers response
    /// endpoint facts supplied by host for master lists.
    pub fn connectionless(&mut self, from: &EndpointFacts, bytes: &[u8], now_ms: i32) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        self.last_packet_ms = now_ms;
        let Some(payload) = bytes.strip_prefix(&[0xff, 0xff, 0xff, 0xff]) else {
            return Self::done(effects);
        };
        let line_end = payload
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(payload.len());
        let line = &payload[..line_end];
        let mut tokens = line
            .split(|b| *b == b' ' || *b == b'\t')
            .filter(|t| !t.is_empty());
        let cmd = tokens.next().unwrap_or(&[]);
        let args: Vec<&[u8]> = tokens.collect();
        let mut dbg = b"CL packet ".to_vec();
        dbg.extend_from_slice(&from.display);
        dbg.extend_from_slice(b": ");
        dbg.extend_from_slice(cmd);
        dbg.push(b'\n');
        Self::console(&mut effects, dbg, true);
        let atoi = |v: Option<&&[u8]>| -> i32 {
            v.map(|t| core::str::from_utf8(t).unwrap_or("0").parse().unwrap_or(0))
                .unwrap_or(0)
        };
        if cmd.eq_ignore_ascii_case(b"challengeResponse") {
            if self.state != SessionState::Connecting {
                Self::console(
                    &mut effects,
                    b"Unwanted challenge response received. Ignored.\n".to_vec(),
                    true,
                );
                return Self::done(effects);
            }
            let echoed = args.get(1).copied();
            if let Some(ver_text) = args.get(2) {
                let ver = atoi(Some(ver_text));
                if ver != self.settings.protocol {
                    if self.settings.legacy_protocol > 0 {
                        self.compat = true;
                        Self::console(&mut effects, format!(
                            "^3Warning: Server reports protocol version {ver}, we have {}. Trying legacy protocol {}.\n",
                            self.settings.protocol, self.settings.legacy_protocol).into_bytes(), false);
                    } else {
                        Self::console(&mut effects, format!(
                            "^3Warning: Server reports protocol version {ver}, we have {}. Trying anyways.\n",
                            self.settings.protocol).into_bytes(), false);
                    }
                }
            } else if self.settings.legacy_protocol > 0 {
                self.compat = true;
            }
            let echoed_ok = echoed.is_some_and(|t| atoi(Some(&t)) == self.challenge);
            if self.compat {
                if Some(from.id) != self.server && !echoed_ok {
                    Self::console(
                        &mut effects,
                        b"Challenge response received from unexpected source. Ignored.\n".to_vec(),
                        true,
                    );
                    return Self::done(effects);
                }
            } else if !echoed_ok {
                Self::console(
                    &mut effects,
                    b"Bad challenge for challengeResponse. Ignored.\n".to_vec(),
                    false,
                );
                return Self::done(effects);
            }
            self.challenge = atoi(args.first());
            self.state = SessionState::Challenging;
            self.connect_packet_count = 0;
            self.connect_time_ms = -99_999;
            self.server = Some(from.id);
            self.server_facts = Some(from.clone());
            Self::console(
                &mut effects,
                format!("challengeResponse: {}\n", self.challenge).into_bytes(),
                true,
            );
            // C returns here; connect goes out on the next frame's
            // CL_CheckForResend (connectTime -99999), not inline.
        } else if cmd.eq_ignore_ascii_case(b"connectResponse") {
            if matches!(
                self.state,
                SessionState::Connected
                    | SessionState::Loading
                    | SessionState::Primed
                    | SessionState::Active
            ) {
                Self::console(
                    &mut effects,
                    b"Dup connect received. Ignored.\n".to_vec(),
                    false,
                );
                return Self::done(effects);
            }
            if self.state != SessionState::Challenging {
                Self::console(
                    &mut effects,
                    b"connectResponse packet while not connecting. Ignored.\n".to_vec(),
                    false,
                );
                return Self::done(effects);
            }
            if Some(from.id) != self.server {
                Self::console(
                    &mut effects,
                    b"connectResponse from wrong address. Ignored.\n".to_vec(),
                    false,
                );
                return Self::done(effects);
            }
            if !self.compat {
                let Some(arg) = args.first() else {
                    Self::console(
                        &mut effects,
                        b"Bad connectResponse received. Ignored.\n".to_vec(),
                        false,
                    );
                    return Self::done(effects);
                };
                if atoi(Some(arg)) != self.challenge {
                    Self::console(
                        &mut effects,
                        b"ConnectResponse with bad challenge received. Ignored.\n".to_vec(),
                        false,
                    );
                    return Self::done(effects);
                }
            }
            self.state = SessionState::Connected;
            self.last_packet_ms = now_ms;
            // Netchan_Setup + send first packet immediately
            // (cl_main.c:2777-2785).
            self.last_packet_sent_ms = -9999;
        } else if cmd.eq_ignore_ascii_case(b"infoResponse") {
            self.server_info(from, payload, now_ms, &mut effects);
        } else if cmd.eq_ignore_ascii_case(b"statusResponse") {
            self.server_status(from, payload, now_ms, &mut effects);
        } else if cmd.eq_ignore_ascii_case(b"echo") {
            if (Some(from.id) == self.server || Some(from.id) == self.settings.rcon_endpoint)
                && let Some(arg) = args.first()
            {
                Self::send(&mut effects, Destination::Endpoint(from.id), Self::oob(arg));
            }
        } else if cmd.eq_ignore_ascii_case(b"keyAuthorize") {
            // Dumped on the floor, as C does.
        } else if cmd.eq_ignore_ascii_case(b"motd") {
            if Some(from.id) == self.settings.motd_endpoint {
                // Cmd_Argv(1) is the quoted info string.
                let info = extract_quoted(line).unwrap_or(&[]);
                if netcode::info::value(info, b"challenge")
                    == self.settings.motd_challenge.as_slice()
                {
                    self.motd = netcode::info::value(info, b"motd").to_vec();
                    effects.push(Effect::Lifecycle {
                        call: LifecycleCall::SetCvar {
                            name: b"cl_motdString".to_vec(),
                            value: self.motd.clone(),
                        },
                    });
                }
            }
        } else if cmd.eq_ignore_ascii_case(b"print") {
            if Some(from.id) == self.server || Some(from.id) == self.settings.rcon_endpoint {
                // MSG_ReadString: 1023-byte truncation, NUL stop,
                // '%' and >127 shown as '.' (msg.c:454).
                let raw = &payload[line_end + 1.min(payload.len() - line_end)..];
                let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                let text: Vec<u8> = raw[..end.min(1023)]
                    .iter()
                    .map(|&b| if b > 127 || b == b'%' { b'.' } else { b })
                    .collect();
                self.server_message = text.clone();
                Self::console(&mut effects, text, false);
            }
        } else if cmd.len() >= 18 && cmd[..18].eq_ignore_ascii_case(b"getserversResponse") {
            self.servers_response(from, payload, false, &mut effects);
        } else if cmd.len() >= 21 && cmd[..21].eq_ignore_ascii_case(b"getserversExtResponse") {
            self.servers_response(from, payload, true, &mut effects);
        } else {
            Self::console(
                &mut effects,
                b"Unknown connectionless packet command.\n".to_vec(),
                true,
            );
        }
        Self::done(effects)
    }

    fn servers_response(
        &mut self,
        from: &EndpointFacts,
        payload: &[u8],
        extended: bool,
        effects: &mut Vec<Effect>,
    ) {
        // CL_ServersResponsePacket (cl_main.c:2517).
        let mut line = b"CL_ServersResponsePacket from ".to_vec();
        line.extend_from_slice(&from.display);
        line.push(b'\n');
        Self::console(effects, line, false);
        if self.num_global_servers == -1 {
            self.num_global_servers = 0;
            self.global_servers.clear();
            self.global_overflow.clear();
        }
        let mut addresses: Vec<EndpointFacts> = Vec::new();
        let mut pos = 0usize;
        while pos < payload.len() {
            if payload[pos] == b'\\' || (extended && payload[pos] == b'/') {
                break;
            }
            pos += 1;
        }
        while pos + 1 < payload.len() && addresses.len() < 256 {
            let ip = if payload[pos] == b'\\' {
                pos += 1;
                if payload.len() - pos < 4 + 2 + 1 {
                    break;
                }
                let address = [
                    payload[pos],
                    payload[pos + 1],
                    payload[pos + 2],
                    payload[pos + 3],
                ];
                pos += 4;
                IpFacts::V4 { address, port: 0 }
            } else if extended && payload[pos] == b'/' {
                pos += 1;
                if payload.len() - pos < 16 + 2 + 1 {
                    break;
                }
                let mut address = [0u8; 16];
                address.copy_from_slice(&payload[pos..pos + 16]);
                pos += 16;
                let scope = match from.ip {
                    Some(IpFacts::V6 { scope, .. }) => scope,
                    _ => 0,
                };
                IpFacts::V6 {
                    address,
                    port: 0,
                    scope,
                }
            } else {
                break;
            };
            let port = u16::from_be_bytes([payload[pos], payload[pos + 1]]);
            pos += 2;
            if payload[pos] != b'\\' && payload[pos] != b'/' {
                break;
            }
            let ip = match ip {
                IpFacts::V4 { address, .. } => IpFacts::V4 { address, port },
                IpFacts::V6 { address, scope, .. } => IpFacts::V6 {
                    address,
                    port,
                    scope,
                },
            };
            addresses.push(facts_for_ip(ip));
        }
        let parsed = addresses.len();
        let mut count = if self.num_global_servers < 0 {
            0
        } else {
            (self.num_global_servers as usize).min(self.global_servers.len())
        };
        let mut i = 0usize;
        while i < addresses.len() && count < 4096 {
            if self.global_servers[..count]
                .iter()
                .any(|entry| same_endpoint(&entry.endpoint, &addresses[i]))
            {
                i += 1;
                continue;
            }
            let entry = BrowserEntry::new(addresses[i].clone());
            if count < self.global_servers.len() {
                self.global_servers[count] = entry;
            } else {
                self.global_servers.push(entry);
            }
            count += 1;
            i += 1;
        }
        if count >= 4096 {
            while i < addresses.len() && self.global_overflow.len() < 4096 {
                self.global_overflow.push(addresses[i].clone());
                i += 1;
            }
        }
        self.num_global_servers = count as i32;
        self.browser_generation = self.browser_generation.wrapping_add(1);
        let total = count + self.global_overflow.len();
        Self::console(
            effects,
            format!("{parsed} servers parsed (total {total})\n").into_bytes(),
            false,
        );
    }

    fn server_info(
        &mut self,
        from: &EndpointFacts,
        payload: &[u8],
        now_ms: i32,
        effects: &mut Vec<Effect>,
    ) {
        // CL_ServerInfoPacket (cl_main.c:3897). MSG_ReadString info,
        // then a second string only on the local-add path.
        let rest = payload.splitn(2, |&b| b == b'\n').nth(1).unwrap_or(&[]);
        let info_end = rest
            .iter()
            .position(|&b| b == b'\n' || b == 0)
            .unwrap_or(rest.len());
        let info = &rest[..info_end.min(1023)];
        let gamename = netcode::info::value(info, b"gamename");
        let game_mismatch = if self.settings.legacy_protocol > 0 && gamename.is_empty() {
            false
        } else {
            gamename.is_empty() || gamename != self.settings.gamename.as_slice()
        };
        if game_mismatch {
            let mut line = b"Game mismatch in info packet: ".to_vec();
            line.extend_from_slice(info);
            line.push(b'\n');
            Self::console(effects, line, true);
            return;
        }
        let prot: i32 = core::str::from_utf8(netcode::info::value(info, b"protocol"))
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
        if prot != self.settings.protocol
            && !(self.settings.legacy_protocol > 0 && prot == self.settings.legacy_protocol)
        {
            let mut line = b"Different protocol info packet: ".to_vec();
            line.extend_from_slice(info);
            line.push(b'\n');
            Self::console(effects, line, true);
            return;
        }
        if let Some(index) = self.ping_requests.iter().position(|p| {
            p.endpoint.id.0 != 0 && p.time_ms == 0 && same_endpoint(&p.endpoint, from)
        }) {
            let ping_ms = now_ms.wrapping_sub(self.ping_requests[index].start_ms);
            self.ping_requests[index].time_ms = ping_ms;
            let mut stored = info[..info.len().min(1023)].to_vec();
            let net_type = match from.ip {
                Some(IpFacts::V4 { .. }) => 1,
                Some(IpFacts::V6 { .. }) => 2,
                None => 0,
            };
            let _ = netcode::info::set(&mut stored, b"nettype", format!("{net_type}").as_bytes());
            self.ping_requests[index].info = stored;
            let mut line = format!("ping time {ping_ms}ms from ").into_bytes();
            // NET_AdrToString: no port.
            line.extend_from_slice(display_without_port(from));
            line.push(b'\n');
            Self::console(effects, line, true);
            self.set_server_info_by_address(from, Some(info), ping_ms);
            // nettype lands through the stored ping info in C's
            // CL_GetPing pass; set it now as the same value.
            for list in [
                BrowserList::Local,
                BrowserList::Global,
                BrowserList::Favorites,
            ] {
                for entry in self.browser_list_mut(list).iter_mut() {
                    if same_endpoint(&entry.endpoint, from) {
                        entry.net_type = net_type;
                    }
                }
            }
            self.browser_generation = self.browser_generation.wrapping_add(1);
            return;
        }
        if self.ping_update_source != Some(BrowserList::Local) {
            return;
        }
        // Local-scan-only entry creation, duplicate refusal, cap 128.
        let mut slot = None;
        for (i, entry) in self.local_servers.iter().enumerate().take(128) {
            if entry.endpoint.id.0 == 0 {
                slot = Some(i);
                break;
            }
            if same_endpoint(&entry.endpoint, from) {
                return;
            }
        }
        let slot = match slot {
            Some(slot) => slot,
            None if self.local_servers.len() < 128 => self.local_servers.len(),
            None => {
                Self::console(
                    effects,
                    b"MAX_OTHER_SERVERS hit, dropping infoResponse\n".to_vec(),
                    true,
                );
                return;
            }
        };
        let visible = self
            .local_servers
            .get(slot)
            .map(|entry| entry.visible)
            .unwrap_or(false);
        let mut entry = BrowserEntry::new(from.clone());
        entry.visible = visible;
        entry.local = true;
        entry.favorite = self
            .favorite_servers
            .iter()
            .any(|fav| same_endpoint(&fav.endpoint, from));
        if slot < self.local_servers.len() {
            self.local_servers[slot] = entry;
        } else {
            self.local_servers.push(entry);
        }
        self.browser_generation = self.browser_generation.wrapping_add(1);
        let second = if info_end < rest.len() && rest[info_end] == b'\n' {
            &rest[info_end + 1..]
        } else {
            &[]
        };
        let second_end = second.iter().position(|&b| b == 0).unwrap_or(second.len());
        let mut second = second[..second_end.min(1023)].to_vec();
        if !second.is_empty() {
            if second.last() != Some(&b'\n') {
                second.push(b'\n');
            }
            let mut line = from.display.clone();
            line.extend_from_slice(b": ");
            line.extend_from_slice(&second);
            Self::console(effects, line, false);
        }
    }

    fn server_status(
        &mut self,
        from: &EndpointFacts,
        payload: &[u8],
        now_ms: i32,
        effects: &mut Vec<Effect>,
    ) {
        // CL_ServerStatusResponse (cl_main.c:4103): matching request
        // only; settings print, player table, stored \-joined text.
        let Some(index) = self
            .status_requests
            .iter()
            .position(|r| same_endpoint_id(r.endpoint, r.facts.as_ref(), from))
        else {
            return;
        };
        let rest = payload.splitn(2, |&b| b == b'\n').nth(1).unwrap_or(&[]);
        let mut lines = rest.split(|&b| b == b'\n');
        let info = lines.next().unwrap_or(&[]);
        let info = &info[..info.len().min(1023)];
        let print = self.status_requests[index].print;
        let mut stored = info.to_vec();
        if print {
            Self::console(effects, b"Server settings:\n".to_vec(), false);
            let mut parts = info.split(|&b| b == b'\\').filter(|p| !p.is_empty());
            while let Some(key) = parts.next() {
                let value = parts.next().unwrap_or(&[]);
                let mut line = alloc::vec![b' '; 24];
                let key = &key[..key.len().min(1023)];
                line[..key.len().min(24)].copy_from_slice(&key[..key.len().min(24)]);
                if key.len() > 24 {
                    line = key.to_vec();
                }
                line.extend_from_slice(value);
                line.push(b'\n');
                Self::console(effects, line, false);
            }
        }
        stored.push(b'\\');
        if print {
            Self::console(effects, b"\nPlayers:\n".to_vec(), false);
            Self::console(effects, b"num: score: ping: name:\n".to_vec(), false);
        }
        for (i, row) in lines.enumerate() {
            if row.is_empty() {
                break;
            }
            let row = &row[..row.len().min(1023)];
            stored.push(b'\\');
            stored.extend_from_slice(row);
            if print {
                let mut fields = row.splitn(3, |&b| b == b' ');
                let score: i32 = core::str::from_utf8(fields.next().unwrap_or(&[]))
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(0);
                let ping: i32 = core::str::from_utf8(fields.next().unwrap_or(&[]))
                    .unwrap_or("0")
                    .parse()
                    .unwrap_or(0);
                let name = fields.next().unwrap_or(b"unknown");
                let mut line = format!("{i:<2}   {score:<3}    {ping:<3}   ").into_bytes();
                line.extend_from_slice(name);
                line.push(b'\n');
                Self::console(effects, line, false);
            }
        }
        stored.push(b'\\');
        stored.truncate(8191);
        self.status_text = stored.clone();
        let request = &mut self.status_requests[index];
        request.text = stored;
        request.time_ms = now_ms;
        request.facts = Some(from.clone());
        request.endpoint = from.id;
        request.pending = false;
        if request.print {
            request.retrieved = true;
        }
    }

    /// LAN_AddServer (cl_ui.c:129): 1 added, 0 duplicate, -1 full.
    pub fn add_server(&mut self, list: BrowserList, name: &[u8], facts: EndpointFacts) -> i32 {
        let max = match list {
            BrowserList::Global => 4096,
            _ => 128,
        };
        let count = match list {
            BrowserList::Local => self
                .local_servers
                .iter()
                .filter(|e| e.endpoint.id.0 != 0)
                .count(),
            BrowserList::Global => {
                if self.num_global_servers < 0 {
                    0
                } else {
                    self.num_global_servers as usize
                }
            }
            BrowserList::Favorites => self.favorite_servers.len(),
        };
        if count >= max {
            return -1;
        }
        if self
            .browser_list_mut(list)
            .iter()
            .any(|e| e.endpoint.id.0 != 0 && same_endpoint(&e.endpoint, &facts))
        {
            return 0;
        }
        let mut entry = BrowserEntry::new(facts);
        entry.hostname = name[..name.len().min(79)].to_vec();
        entry.visible = true;
        entry.favorite = list == BrowserList::Favorites;
        entry.local = list == BrowserList::Local;
        match list {
            BrowserList::Local => {
                if let Some(slot) = self.local_servers.iter_mut().find(|e| e.endpoint.id.0 == 0) {
                    *slot = entry;
                } else {
                    self.local_servers.push(entry);
                }
            }
            BrowserList::Global => {
                self.global_servers.push(entry);
                self.num_global_servers = self.global_servers.len() as i32;
            }
            BrowserList::Favorites => self.favorite_servers.push(entry),
        }
        self.browser_generation = self.browser_generation.wrapping_add(1);
        1
    }

    pub fn add_favorite(&mut self, facts: EndpointFacts) -> i32 {
        self.add_server(BrowserList::Favorites, &[], facts)
    }

    pub fn remove_server(&mut self, list: BrowserList, facts: &EndpointFacts) {
        let mut removed = false;
        match list {
            BrowserList::Local => {
                if let Some(i) = self
                    .local_servers
                    .iter()
                    .position(|e| same_endpoint(&e.endpoint, facts))
                {
                    self.local_servers.remove(i);
                    removed = true;
                }
            }
            BrowserList::Global => {
                if let Some(i) = self
                    .global_servers
                    .iter()
                    .position(|e| same_endpoint(&e.endpoint, facts))
                {
                    self.global_servers.remove(i);
                    self.num_global_servers = self.global_servers.len() as i32;
                    removed = true;
                }
            }
            BrowserList::Favorites => {
                if let Some(i) = self
                    .favorite_servers
                    .iter()
                    .position(|e| same_endpoint(&e.endpoint, facts))
                {
                    self.favorite_servers.remove(i);
                    removed = true;
                }
            }
        }
        if removed {
            self.browser_generation = self.browser_generation.wrapping_add(1);
        }
    }

    pub fn ping_queue_count(&self) -> i32 {
        self.ping_requests.len() as i32
    }
    pub fn clear_ping(&mut self, n: i32) {
        if n >= 0 && (n as usize) < self.ping_requests.len() {
            self.ping_requests.remove(n as usize);
        }
    }
    pub fn get_ping(&mut self, n: i32, now_ms: i32) -> (Vec<u8>, i32) {
        let Some(ping) = self.ping_requests.get(n as usize).cloned() else {
            return (Vec::new(), 0);
        };
        if n < 0 {
            return (Vec::new(), 0);
        }
        let mut time = ping.time_ms;
        if time == 0 {
            time = now_ms.wrapping_sub(ping.start_ms);
            let max_ping = self.settings.max_ping.max(100);
            if time < max_ping {
                time = 0;
            }
        }
        self.set_server_info_by_address(&ping.endpoint, Some(&ping.info), ping.time_ms);
        (ping.endpoint.display, time)
    }
    pub fn get_ping_info(&self, n: i32) -> Vec<u8> {
        if n < 0 {
            return Vec::new();
        }
        self.ping_requests
            .get(n as usize)
            .map(|p| p.info.clone())
            .unwrap_or_default()
    }
    pub fn reset_status_requests(&mut self) {
        for r in &mut self.status_requests {
            r.retrieved = true;
            r.pending = false;
        }
    }
    pub fn reset_status_request(&mut self, facts: &EndpointFacts) {
        if let Some(r) = self
            .status_requests
            .iter_mut()
            .find(|r| same_endpoint_id(r.endpoint, r.facts.as_ref(), facts))
        {
            r.retrieved = true;
        }
    }
    /// Seed/replace browser lists from retained servercache.dat facts.
    /// Favorites/global ownership moves to domain before any mirror.
    pub fn seed_browser_cache(&mut self, global: Vec<BrowserEntry>, favorites: Vec<BrowserEntry>) {
        self.global_servers = global;
        self.num_global_servers = self.global_servers.len() as i32;
        self.favorite_servers = favorites;
        self.browser_generation = self.browser_generation.wrapping_add(1);
    }
    pub fn browser_count(&self, list: BrowserList) -> i32 {
        match list {
            BrowserList::Local => self
                .local_servers
                .iter()
                .filter(|e| e.endpoint.id.0 != 0)
                .count() as i32,
            BrowserList::Global => {
                if self.num_global_servers < 0 {
                    0
                } else {
                    self.num_global_servers
                }
            }
            BrowserList::Favorites => self.favorite_servers.len() as i32,
        }
    }
    pub fn server_visible(&self, list: BrowserList, index: i32) -> bool {
        self.browser_entries(list)
            .get(index as usize)
            .map(|e| e.visible)
            .unwrap_or(false)
    }
    pub fn server_ping(&self, list: BrowserList, index: i32) -> i32 {
        self.browser_entries(list)
            .get(index as usize)
            .map(|e| e.ping_ms)
            .unwrap_or(-1)
    }
    pub fn compare_servers(&self, list: BrowserList, key: i32, dir: i32, a: i32, b: i32) -> i32 {
        let entries = self.browser_entries(list);
        let (Some(x), Some(y)) = (entries.get(a as usize), entries.get(b as usize)) else {
            return 0;
        };
        // LAN_CompareServers (cl_ui.c:376, ui_public.h SORT_*).
        let lower = |v: &[u8]| v.iter().map(|c| c.to_ascii_lowercase()).collect::<Vec<_>>();
        let ord = match key {
            0 => lower(&x.hostname).cmp(&lower(&y.hostname)),
            1 => lower(&x.mapname).cmp(&lower(&y.mapname)),
            2 => {
                if x.clients == y.clients {
                    x.max_clients.cmp(&y.max_clients)
                } else {
                    x.clients.cmp(&y.clients)
                }
            }
            3 => x.game_type.cmp(&y.game_type),
            4 => x.ping_ms.cmp(&y.ping_ms),
            _ => core::cmp::Ordering::Equal,
        };
        let res = match ord {
            core::cmp::Ordering::Less => -1,
            core::cmp::Ordering::Greater => 1,
            core::cmp::Ordering::Equal => 0,
        };
        if dir != 0 { -res } else { res }
    }
    /// Server-browser read surface for retained UI (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        match list {
            BrowserList::Local => self
                .local_servers
                .iter()
                .filter(|entry| entry.endpoint.id.0 != 0)
                .collect(),
            BrowserList::Global => {
                let count = if self.num_global_servers < 0 {
                    0
                } else {
                    (self.num_global_servers as usize).min(self.global_servers.len())
                };
                self.global_servers[..count].iter().collect()
            }
            BrowserList::Favorites => self.favorite_servers.iter().collect(),
        }
    }
}

fn same_endpoint(a: &EndpointFacts, b: &EndpointFacts) -> bool {
    if a.id.0 != 0 && a.id == b.id {
        return true;
    }
    match (a.ip, b.ip) {
        (Some(x), Some(y)) => x == y,
        _ => !a.display.is_empty() && a.display == b.display,
    }
}

fn same_endpoint_id(id: EndpointId, facts: Option<&EndpointFacts>, from: &EndpointFacts) -> bool {
    id == from.id || facts.is_some_and(|facts| same_endpoint(facts, from))
}

fn display_without_port(facts: &EndpointFacts) -> &[u8] {
    match facts.ip {
        Some(IpFacts::V6 { .. }) => {
            // [addr]:port -> [addr]
            match facts.display.iter().rposition(|&b| b == b']') {
                Some(end) => &facts.display[..=end],
                None => &facts.display,
            }
        }
        _ => match facts.display.iter().rposition(|&b| b == b':') {
            Some(end) => &facts.display[..end],
            None => &facts.display,
        },
    }
}

fn facts_for_ip(ip: IpFacts) -> EndpointFacts {
    // Deterministic opaque identity for a master-listed address until
    // the host resolves/registers it with the adapter; IP facts and
    // display carry the legacy spelling. Host resolution replaces
    // this identity with the adapter's (ClientHost boundary).
    let mut hash = 0xcbf29ce484222325u64;
    let mut mix = |byte: u8| {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    };
    let (display, locality) = match ip {
        IpFacts::V4 { address, port } => {
            mix(4);
            for byte in address {
                mix(byte);
            }
            for byte in port.to_be_bytes() {
                mix(byte);
            }
            let locality = if address[0] == 127 {
                Locality::Local
            } else if address[0] == 10
                || (address[0] == 172 && (16..32).contains(&address[1]))
                || (address[0] == 192 && address[1] == 168)
                || (address[0] == 169 && address[1] == 254)
            {
                Locality::Lan
            } else {
                Locality::Remote
            };
            (
                format!(
                    "{}.{}.{}.{}:{}",
                    address[0], address[1], address[2], address[3], port
                )
                .into_bytes(),
                locality,
            )
        }
        IpFacts::V6 {
            address,
            port,
            scope,
        } => {
            mix(6);
            for byte in address {
                mix(byte);
            }
            for byte in port.to_be_bytes() {
                mix(byte);
            }
            for byte in scope.to_be_bytes() {
                mix(byte);
            }
            let locality = if address == [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1] {
                Locality::Local
            } else if address[0] & 0xfe == 0xfc || (address[0] == 0xfe && address[1] & 0xc0 == 0x80)
            {
                Locality::Lan
            } else {
                Locality::Remote
            };
            let groups: Vec<u8> = (0..8)
                .map(|i| {
                    format!(
                        "{:x}",
                        u16::from_be_bytes([address[2 * i], address[2 * i + 1]])
                    )
                })
                .collect::<alloc::vec::Vec<_>>()
                .join(":")
                .into_bytes();
            let mut display = alloc::vec![b'['];
            display.extend_from_slice(&groups);
            display.extend_from_slice(format!("]:{port}").as_bytes());
            (display, locality)
        }
    };
    EndpointFacts {
        id: EndpointId(hash | 1),
        display,
        locality,
        ip: Some(ip),
    }
}

fn extract_quoted(line: &[u8]) -> Option<&[u8]> {
    let start = line.iter().position(|&b| b == b'"')? + 1;
    let end = line[start..].iter().position(|&b| b == b'"')? + start;
    Some(&line[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaffold_defaults_are_disconnected() {
        let core = ClientCore::default();
        assert_eq!(core.state, SessionState::Disconnected);
        assert_eq!(core.settings.rate, 25_000);
    }

    fn facts(id: u64, locality: Locality) -> EndpointFacts {
        EndpointFacts {
            id: EndpointId(id),
            display: b"203.0.113.1:27960".to_vec(),
            locality,
            ip: Some(IpFacts::V4 {
                address: [203, 0, 113, 1],
                port: 27960,
            }),
        }
    }
    fn sends(e: &Effects) -> Vec<Vec<u8>> {
        e.effects
            .iter()
            .filter_map(|x| match x {
                Effect::Send { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .collect()
    }
    fn consoles(e: &Effects) -> Vec<Vec<u8>> {
        e.effects
            .iter()
            .filter_map(|x| match x {
                Effect::Console { line, .. } => Some(line.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn remote_challenge_next_frame_connect_disconnect_reconnect_timeout() {
        let settings = ClientSettings {
            client_challenge: 1234,
            qport: 27961,
            userinfo:
                br"\name\Tester\rate\25000\snaps\20\model\sarge/default\headmodel\sarge/default"
                    .to_vec(),
            authorize_facts: Some(facts(99, Locality::Remote)),
            cdkey: b"abcd-efgh-ijkl-mnop-qrst-uvwx-yz12-3456-7890".to_vec(),
            ..ClientSettings::default()
        };
        let mut core = ClientCore::new(settings);
        core.settings.motd_enabled = false;
        let e = core.connect_to(facts(1, Locality::Remote), 10_000);
        assert_eq!(core.state, SessionState::Connecting);
        assert!(
            sends(&e)
                .iter()
                .any(|b| b.ends_with(b"getchallenge 1234 Quake3Arena"))
        );
        // cdkey: first 32 bytes then filter, so trailing digits past
        // byte 32 never appear.
        let authorize = sends(&e)
            .into_iter()
            .find(|b| b.windows(15).any(|w| w == b"getKeyAuthorize"))
            .unwrap();
        assert!(authorize.ends_with(b"getKeyAuthorize 0 abcdefghijklmnopqrstuvwxyz"));
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Resolving authorize.quake3arena.com\n")
        );
        // resend gate; authorize resolution cached, no second lines.
        assert!(sends(&core.check_for_resend(11_000)).is_empty());
        let resend = core.check_for_resend(13_000);
        assert_eq!(sends(&resend).len(), 2);
        assert!(
            !consoles(&resend)
                .iter()
                .any(|l| l.starts_with(b"Resolving"))
        );
        // challengeResponse records state only; connect next frame.
        let e = core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffchallengeResponse 777 1234 71",
            13_100,
        );
        assert_eq!(core.state, SessionState::Challenging);
        assert_eq!(core.challenge, 777);
        assert!(sends(&e).is_empty());
        let e = core.check_for_resend(13_101);
        let connect = sends(&e).pop().unwrap();
        assert!(connect.starts_with(b"\xff\xff\xff\xffconnect "));
        let unpacked = netcode::packet::unpack(&connect[12..], 1024);
        assert!(unpacked.starts_with(b"\""));
        assert!(unpacked.windows(14).any(|w| w == br"\challenge\777"));
        core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffconnectResponse 777",
            13_200,
        );
        assert_eq!(core.state, SessionState::Connected);
        // Packet-real disconnect: three sequenced writes, no invented
        // console lines, session cleared.
        let e = core.disconnect(b"quit");
        let packets = sends(&e);
        assert_eq!(packets.len(), 3);
        assert!(!consoles(&e).iter().any(|l| l == b"disconnect-packet\n"));
        let sequences: Vec<i32> = packets
            .iter()
            .map(|p| i32::from_le_bytes([p[0], p[1], p[2], p[3]]))
            .collect();
        assert_eq!(sequences, alloc::vec![1, 2, 3]);
        assert_eq!(core.state, SessionState::Disconnected);
        assert!(core.server.is_none() && core.reliable_out.is_empty());
        // Reconnect: fresh client challenge in getchallenge.
        let e = core.reconnect(21_000, 5678);
        assert_eq!(core.state, SessionState::Connecting);
        assert_eq!(core.challenge, 5678);
        assert!(
            sends(&e)
                .iter()
                .any(|b| b.ends_with(b"getchallenge 5678 Quake3Arena"))
        );
        // Timeout path still disconnects with packet writes.
        core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffchallengeResponse 888 5678 71",
            21_100,
        );
        core.check_for_resend(21_101);
        core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffconnectResponse 888",
            21_200,
        );
        core.settings.timeout_ms = 1000;
        let mut last = Effects::default();
        for i in 0..6 {
            last = core.check_timeout(30_000 + i);
        }
        assert_eq!(core.state, SessionState::Disconnected);
        assert_eq!(sends(&last).len(), 3);
    }

    #[test]
    fn local_connect_skips_challenge_and_bad_challenge_ignored() {
        let mut core = ClientCore::default();
        core.settings.motd_enabled = false;
        core.connect_to(facts(2, Locality::Local), 0);
        assert_eq!(core.state, SessionState::Challenging);
        let mut core = ClientCore::default();
        core.settings.motd_enabled = false;
        core.settings.client_challenge = 5;
        core.connect_to(facts(1, Locality::Remote), 0);
        core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffchallengeResponse 9 999 71",
            10,
        );
        assert_eq!(core.state, SessionState::Connecting);
    }

    #[test]
    fn authorize_and_motd_resolution_failure_lines() {
        let mut core = ClientCore::default();
        core.settings.client_challenge = 5;
        // MOTD enabled, no facts: resolving + failure, then connect.
        let e = core.connect_to(facts(1, Locality::Remote), 0);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Resolving update.quake3arena.com\n")
        );
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Couldn't resolve address\n")
        );
        assert!(
            !sends(&e)
                .iter()
                .any(|b| b.windows(7).any(|w| w == b"getmotd"))
        );
        // Authorize failure also lines and sends no getKeyAuthorize.
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Resolving authorize.quake3arena.com\n")
        );
        assert!(
            !sends(&e)
                .iter()
                .any(|b| b.windows(15).any(|w| w == b"getKeyAuthorize"))
        );
    }

    #[test]
    fn browser_servers_response_parse_dedupe_overflow_counts() {
        let mut core = ClientCore {
            num_global_servers: -1,
            ..ClientCore::default()
        };
        let mut packet = b"\xff\xff\xff\xffgetserversResponse".to_vec();
        // Two IPv4, one duplicate, terminator backslash.
        for addr in [[10, 0, 0, 1], [10, 0, 0, 2], [10, 0, 0, 1]] {
            packet.push(b'\\');
            packet.extend_from_slice(&addr);
            packet.extend_from_slice(&27960u16.to_be_bytes());
        }
        packet.push(b'\\');
        let e = core.connectionless(&facts(9, Locality::Remote), &packet, 1000);
        assert_eq!(core.browser_entries(BrowserList::Global).len(), 2);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"3 servers parsed (total 2)\n")
        );
        assert_eq!(core.global_servers[0].endpoint.display, b"10.0.0.1:27960");
        assert_eq!(core.global_servers[0].ping_ms, -1);
        // Extended IPv6.
        let mut packet = b"\xff\xff\xff\xffgetserversExtResponse".to_vec();
        packet.push(b'/');
        packet.extend_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        packet.extend_from_slice(&27961u16.to_be_bytes());
        packet.push(b'\\');
        packet.extend_from_slice(&[192, 168, 1, 5]);
        packet.extend_from_slice(&27962u16.to_be_bytes());
        packet.push(b'/');
        let e = core.connectionless(&facts(9, Locality::Remote), &packet, 1100);
        assert_eq!(core.browser_entries(BrowserList::Global).len(), 4);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"2 servers parsed (total 4)\n")
        );
        assert!(matches!(
            core.global_servers[2].endpoint.ip,
            Some(IpFacts::V6 { port: 27961, .. })
        ));
        assert_eq!(core.global_servers[3].endpoint.locality, Locality::Lan);
        // Overflow: fill to cap in one packet family is 256/packet;
        // simulate near-cap state then parse past it.
        core.global_servers = (0..4095)
            .map(|i| {
                BrowserEntry::new(facts_for_ip(IpFacts::V4 {
                    address: [10, (i >> 16) as u8, (i >> 8) as u8, i as u8],
                    port: 27960,
                }))
            })
            .collect();
        core.num_global_servers = 4095;
        core.global_overflow.clear();
        let mut packet = b"\xff\xff\xff\xffgetserversResponse".to_vec();
        for last in [1u8, 2, 3] {
            packet.push(b'\\');
            packet.extend_from_slice(&[203, 0, 113, last]);
            packet.extend_from_slice(&27960u16.to_be_bytes());
        }
        packet.push(b'\\');
        let e = core.connectionless(&facts(9, Locality::Remote), &packet, 1200);
        assert_eq!(core.num_global_servers, 4096);
        assert_eq!(core.global_overflow.len(), 2);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"3 servers parsed (total 4098)\n")
        );
    }

    #[test]
    fn browser_scan_global_favorites_visible_pings() {
        let mut core = ClientCore::default();
        let e = core.local_servers_scan();
        let destinations: Vec<Destination> = e
            .effects
            .iter()
            .filter_map(|x| match x {
                Effect::Send { to, .. } => Some(*to),
                _ => None,
            })
            .collect();
        assert_eq!(destinations.len(), 16);
        assert_eq!(destinations[0], Destination::Broadcast { port: 27960 });
        assert_eq!(destinations[1], Destination::Multicast { port: 27960 });
        assert_eq!(destinations[15], Destination::Multicast { port: 27963 });
        assert_eq!(core.ping_update_source, Some(BrowserList::Local));
        // Global request generation: legacy gamename, keywords.
        core.settings.master_servers[0] = b"master.example".to_vec();
        let master = facts(20, Locality::Remote);
        let e = core.global_servers_request(1, b"71", &[b"empty"], &[Some(master.clone())]);
        assert_eq!(core.num_global_servers, -1);
        assert!(sends(&e)[0].ends_with(b"getservers 71 empty"));
        // Non-legacy gamename and IPv6 master ext query.
        core.settings.gamename = b"baseoa".to_vec();
        let e = core.global_servers_request(1, b"71", &[], &[Some(master)]);
        assert!(sends(&e)[0].ends_with(b"getservers baseoa 71"));
        let mut v6 = facts(21, Locality::Remote);
        v6.ip = Some(IpFacts::V6 {
            address: [0x20; 16],
            port: 27950,
            scope: 0,
        });
        let e = core.global_servers_request(1, b"71", &[], &[Some(v6.clone())]);
        assert!(sends(&e)[0].ends_with(b"getserversExt baseoa 71"));
        core.settings.net_enabled_v4 = false;
        let e = core.global_servers_request(1, b"71", &[], &[Some(v6)]);
        assert!(sends(&e)[0].ends_with(b"getserversExt baseoa 71 ipv6"));
        // Favorites refresh queues visible pings once.
        assert_eq!(core.add_favorite(facts(30, Locality::Lan)), 1);
        assert_eq!(core.add_favorite(facts(30, Locality::Lan)), 0);
        let (status, e) = core.refresh_favorites(5000);
        assert!(status);
        assert_eq!(sends(&e).len(), 1);
        let (_, e) = core.refresh_favorites(5100);
        assert!(sends(&e).is_empty());
    }

    #[test]
    fn browser_info_status_motd_rcon_print_echo() {
        let mut core = ClientCore::default();
        core.settings.motd_facts = Some(facts(50, Locality::Remote));
        core.settings.motd_endpoint = Some(EndpointId(50));
        core.settings.motd_challenge = b"abc".to_vec();
        // Gamename mismatch rejected before ping matching.
        core.ping(facts(3, Locality::Lan), 1000);
        core.connectionless(
            &facts(3, Locality::Lan),
            b"\xff\xff\xff\xffinfoResponse\n\\gamename\\other\\hostname\\srv\\protocol\\71\n",
            1010,
        );
        assert_eq!(core.ping_requests[0].time_ms, 0);
        core.connectionless(&facts(3, Locality::Lan),
            b"\xff\xff\xff\xffinfoResponse\n\\gamename\\Quake3Arena\\hostname\\srv\\mapname\\aggressor\\clients\\2\\sv_maxclients\\8\\protocol\\71\\game\\baseoa\\gametype\\0\n", 1042);
        assert_eq!(core.ping_requests[0].time_ms, 42);
        // No browser entry from ping alone when not local-scanning.
        assert!(core.browser_entries(BrowserList::Local).is_empty());
        // Local scan entry creation + duplicate refusal.
        core.local_servers_scan();
        core.connectionless(&facts(3, Locality::Lan),
            b"\xff\xff\xff\xffinfoResponse\n\\gamename\\Quake3Arena\\hostname\\srv\\protocol\\71\nsecond line\n", 2000);
        assert_eq!(core.browser_entries(BrowserList::Local).len(), 1);
        core.connectionless(
            &facts(3, Locality::Lan),
            b"\xff\xff\xff\xffinfoResponse\n\\gamename\\Quake3Arena\\hostname\\srv\\protocol\\71\n",
            2010,
        );
        assert_eq!(core.browser_entries(BrowserList::Local).len(), 1);
        // Status: unmatched ignored, matched prints settings+players.
        let e = core.connectionless(
            &facts(44, Locality::Remote),
            b"\xff\xff\xff\xffstatusResponse\n\\hostname\\nope\n1 2 \"X\"\n",
            2100,
        );
        assert!(!consoles(&e).iter().any(|l| l == b"Server settings:\n"));
        core.request_status(EndpointId(3), 2200);
        let e = core.connectionless(&facts(3, Locality::Lan),
            b"\xff\xff\xff\xffstatusResponse\n\\hostname\\srv\\mapname\\aggressor\n10 20 \"Tester\"\n-1 30 \"Other\"\n", 2210);
        assert!(!core.status_requests[0].pending);
        assert!(core.status_requests[0].retrieved);
        let lines = consoles(&e);
        assert!(lines.iter().any(|l| l == b"Server settings:\n"));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with(b"hostname") && l.ends_with(b"srv\n"))
        );
        assert!(lines.iter().any(|l| l == b"\nPlayers:\n"));
        assert!(lines.iter().any(|l| l == b"num: score: ping: name:\n"));
        assert!(lines.iter().any(|l| l.ends_with(b"\"Tester\"\n")));
        assert_eq!(
            core.status_requests[0].text,
            b"\\hostname\\srv\\mapname\\aggressor\\\\10 20 \"Tester\"\\-1 30 \"Other\"\\"
        );
        core.connectionless(
            &facts(50, Locality::Remote),
            b"\xff\xff\xff\xffmotd \"\\challenge\\abc\\motd\\hello\"",
            3000,
        );
        assert_eq!(core.motd, b"hello");
        let e = core.rcon(b"status");
        assert!(
            matches!(&e.effects[0], Effect::Console{line,..} if line.starts_with(b"You must set"))
        );
        core.settings.rcon_password = b"secret".to_vec();
        core.settings.rcon_address = b"203.0.113.1".to_vec();
        core.settings.rcon_endpoint = Some(EndpointId(3));
        let e = core.rcon(b"status");
        assert!(sends(&e)[0].ends_with(b"rcon secret status\0"));
        core.server = Some(EndpointId(3));
        // Print truncation + portable translation.
        let mut packet = b"\xff\xff\xff\xffprint\n".to_vec();
        packet.extend_from_slice(&alloc::vec![b'a'; 2000]);
        packet.push(b'%');
        core.connectionless(&facts(3, Locality::Lan), &packet, 4000);
        assert_eq!(core.server_message.len(), 1023);
        let e = core.connectionless(&facts(3, Locality::Lan), b"\xff\xff\xff\xffecho pong", 4001);
        assert!(sends(&e)[0].ends_with(b"pong"));
    }

    #[test]
    fn pure_facts_judgment_real() {
        let mut paks = PakFacts {
            referenced_names: alloc::vec![b"baseq3/pak0".to_vec(), b"missionpack/pak2".to_vec()],
            referenced_checksums: b"111 -222 ".to_vec(),
            base_dir: b"baseq3".to_vec(),
            base_paks: 9,
            mission_dir: Some(b"missionpack".to_vec()),
            mission_paks: 4,
            current_game_dir: b"baseoa".to_vec(),
            cgame_pure_checksum: Some(111),
            ui_pure_checksum: Some(-222),
            general_pure_checksums: alloc::vec![111, -222, 333],
            checksum_feed: 0x1234_5678,
            server_id: 500,
            referenced_pure_report: Vec::new(),
            ..PakFacts::default()
        };
        paks.referenced_pure_report = ClientCore::expected_pure_report(&paks).unwrap();
        let mut core = ClientCore::default();
        assert_eq!(core.judge_pak_facts(&paks), PakJudgment::Ok);
        let e = core.send_pure_checksums(&paks);
        assert!(e.effects.is_empty());
        assert_eq!(core.reliable_out.len(), 1);
        assert!(core.reliable_out[0].1.starts_with(b"cp 500 111 -222 @"));
        let mut bad = paks.clone();
        bad.referenced_pure_report = b"111 -222 @ 1 2 3 4".to_vec();
        assert_eq!(core.judge_pak_facts(&bad), PakJudgment::ReportMismatch);
        let e = core.send_pure_checksums(&bad);
        // C always sends cp; server judges. Never sit primed
        // silent, never self-disconnect (cl_main.c:1914).
        assert!(e.effects.is_empty());
        assert_eq!(core.reliable_out.len(), 2);
        assert!(core.reliable_out[1].1.starts_with(b"cp 500 "));
        let mut bad = paks.clone();
        bad.mission_paks = 0;
        assert_eq!(core.judge_pak_facts(&bad), PakJudgment::BadMissionIdentity);
    }
    #[test]
    fn m71b_seeded_favorites_ping_status_nextdemo() {
        // M7.1b: seeded cache favorites survive refresh; ping/status
        // helpers read Rust domain; nextdemo clears and runs now.
        let mut core = ClientCore::default();
        let mut fav = BrowserEntry::new(facts(30, Locality::Lan));
        fav.hostname = b"fav".to_vec();
        fav.favorite = true;
        core.seed_browser_cache(Vec::new(), alloc::vec![fav]);
        assert_eq!(core.browser_count(BrowserList::Favorites), 1);
        let (status, _) = core.refresh_favorites(5000);
        assert!(status);
        assert_eq!(core.browser_count(BrowserList::Favorites), 1);
        assert_eq!(core.favorite_servers[0].hostname, b"fav");
        assert_eq!(core.ping_queue_count(), 1);
        let (display, ping) = core.get_ping(0, 5100);
        assert!(!display.is_empty());
        assert!(ping >= 0);
        core.clear_ping(0);
        assert_eq!(core.ping_queue_count(), 0);
        core.settings.next_demo = b"demo next".to_vec();
        let e = core.next_demo();
        assert!(core.settings.next_demo.is_empty());
        assert!(e.effects.iter().any(|x| matches!(
            x,
            Effect::Lifecycle {
                call: LifecycleCall::ClearNextDemo
            }
        )));
        assert!(e.effects.iter().any(|x| matches!(x,
            Effect::Lifecycle { call: LifecycleCall::RunCommand {
                command, execute_now: true } } if command == b"demo next")));
    }
    #[test]
    fn browser_generation_bumps_on_mutations() {
        let mut core = ClientCore::default();
        let g0 = core.browser_generation;
        let ep = facts(31, Locality::Lan);
        core.seed_browser_cache(Vec::new(), alloc::vec![BrowserEntry::new(ep.clone())]);
        let g1 = core.browser_generation;
        assert!(g1 > g0);
        core.mark_server_visible(BrowserList::Favorites, 0, false);
        let g2 = core.browser_generation;
        assert!(g2 > g1);
        core.reset_pings(BrowserList::Favorites);
        let g3 = core.browser_generation;
        assert!(g3 > g2);
        core.remove_server(BrowserList::Favorites, &ep);
        let g4 = core.browser_generation;
        assert!(g4 > g3);
        // Removing an absent entry leaves the generation unchanged.
        core.remove_server(BrowserList::Favorites, &ep);
        assert_eq!(core.browser_generation, g4);
        assert_eq!(core.add_server(BrowserList::Favorites, b"srv", ep), 1);
        assert!(core.browser_generation > g4);
    }
}
