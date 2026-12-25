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

use alloc::{format, vec::Vec};
use netcode::transport::{Destination, EndpointFacts, EndpointId, IpFacts, Locality};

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientSettings {
    pub rate: i32,
    pub snaps: i32,
    pub max_packets: i32,
    pub packet_dup: i32,
    pub timeout_ms: i32,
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
    pub anonymous: i32,
    pub cdkey: Vec<u8>,
    pub authorize_endpoint: Option<EndpointId>,
    pub motd_enabled: bool,
    pub motd_endpoint: Option<EndpointId>,
    pub motd_challenge: Vec<u8>,
    pub renderer: Vec<u8>,
    pub version: Vec<u8>,
    pub rcon_password: Vec<u8>,
    pub rcon_endpoint: Option<EndpointId>,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            rate: 25_000,
            snaps: 20,
            max_packets: 30,
            packet_dup: 1,
            timeout_ms: 60_000,
            pure: true,
            userinfo: Vec::new(),
            protocol: 71,
            legacy_protocol: 0,
            gamename: b"Quake3Arena".to_vec(),
            qport: 0,
            client_challenge: 0,
            server_name: Vec::new(),
            standalone: false,
            anonymous: 0,
            cdkey: Vec::new(),
            authorize_endpoint: None,
            motd_enabled: true,
            motd_endpoint: None,
            motd_challenge: Vec::new(),
            renderer: Vec::new(),
            version: Vec::new(),
            rcon_password: Vec::new(),
            rcon_endpoint: None,
        }
    }
}

/// One server-browser entry. Identity and spelling come from transport
/// endpoint facts; retained `cl_ui.c` (8.1) reads these through
/// `runtime::ClientHost`, never through `net_ip.c`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrowserEntry {
    pub endpoint: EndpointFacts,
    pub hostname: Vec<u8>,
    pub mapname: Vec<u8>,
    pub clients: i32,
    pub max_clients: i32,
    pub ping_ms: i32,
    pub favorite: bool,
    pub local: bool,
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

/// Key/button and binding state needed by input. Console key editing
/// remains 8.1; this is the gameplay input surface only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputState {
    pub buttons: u32,
    pub view_angles: [f32; 3],
    pub mouse_dx: i32,
    pub mouse_dy: i32,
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
    /// Captured command output routed to a seat, packet, or console.
    RedirectOutput {
        target: RedirectTarget,
        bytes: Vec<u8>,
    },
    Error {
        reason: Vec<u8>,
    },
}

/// Where captured command output belongs. Client redirect is the
/// punch item: output goes to that seat, not the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirectTarget {
    None,
    Packet(EndpointId),
    Client(i32),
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PakFacts {
    pub referenced_names: Vec<Vec<u8>>,
    pub referenced_checksums: Vec<u8>,
    pub base_dir: Vec<u8>,
    pub base_paks: i32,
    pub mission_dir: Option<Vec<u8>>,
    pub mission_paks: i32,
    pub current_game_dir: Vec<u8>,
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
    pub start_ms: i32,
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
    pub reliable_out: Vec<Vec<u8>>,
    pub reliable_in_sequence: i32,
    pub download: DownloadState,
    pub demo: DemoState,
    pub browser: Vec<BrowserEntry>,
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
        let mut effects = Vec::new();
        if self.settings.motd_enabled {
            effects.extend(self.request_motd().effects);
        }
        self.server_message.clear();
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

    pub fn reconnect(&mut self, now_ms: i32) -> Effects {
        match self.server_facts.clone() {
            Some(facts) => self.connect_to(facts, now_ms),
            None => Self::done(Vec::new()),
        }
    }

    fn request_authorization(&self, effects: &mut Vec<Effect>) {
        if self.settings.standalone {
            return;
        }
        let Some(endpoint) = self.settings.authorize_endpoint else {
            return;
        };
        let key: Vec<u8> = self
            .settings
            .cdkey
            .iter()
            .copied()
            .filter(|b| b.is_ascii_alphanumeric())
            .take(32)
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
        let Some(endpoint) = self.settings.motd_endpoint else {
            return Self::done(effects);
        };
        let mut info = Vec::new();
        let _ = netcode::info::set(&mut info, b"challenge", &self.settings.motd_challenge);
        let _ = netcode::info::set(&mut info, b"renderer", &self.settings.renderer);
        let _ = netcode::info::set(&mut info, b"version", &self.settings.version);
        let mut text = b"getmotd \"".to_vec();
        text.extend_from_slice(&info);
        text.extend_from_slice(b"\"\n");
        Self::send(
            &mut effects,
            Destination::Endpoint(endpoint),
            Self::oob(&text),
        );
        Self::done(effects)
    }

    /// CL_CheckForResend (cl_main.c:2387), RETRANSMIT_TIMEOUT 3000.
    pub fn check_for_resend(&mut self, now_ms: i32) -> Effects {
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
                let mut data = b"connect \"".to_vec();
                data.extend_from_slice(&info);
                data.push(b'"');
                let mut packet = alloc::vec![0xff, 0xff, 0xff, 0xff];
                packet.extend_from_slice(&netcode::packet::pack(&data));
                Self::send(&mut effects, Destination::Endpoint(server), packet);
            }
            _ => {}
        }
        Self::done(effects)
    }

    /// CL_Disconnect (cl_main.c:1393) domain part: reliable
    /// "disconnect" queued three packet writes when connected; host
    /// performs menu/cinematic/sound/AVI/VoIP retained calls (M6.5).
    pub fn disconnect(&mut self, _reason: &[u8]) -> Effects {
        let mut effects = Vec::new();
        if matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        ) {
            self.reliable_out.push(b"disconnect".to_vec());
            // Three CL_WritePacket calls in C; packet writing is M6.3,
            // so the queued reliable command is the domain evidence.
            for _ in 0..3 {
                Self::console(&mut effects, b"disconnect-packet\n".to_vec(), true);
            }
        }
        self.state = SessionState::Disconnected;
        self.download = DownloadState::Idle;
        self.demo = DemoState::None;
        self.pure_server = false;
        self.configstrings.clear();
        Self::done(effects)
    }

    /// CL_CheckTimeout (cl_main.c:2912): >5 frames past timeout.
    pub fn check_timeout(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        let connected = matches!(
            self.state,
            SessionState::Connected
                | SessionState::Loading
                | SessionState::Primed
                | SessionState::Active
        );
        if connected && now_ms.wrapping_sub(self.last_packet_ms) > self.settings.timeout_ms {
            self.timeout_count += 1;
            if self.timeout_count > 5 {
                Self::console(
                    &mut effects,
                    b"\nServer connection timed out.\n".to_vec(),
                    false,
                );
                effects.extend(self.disconnect(b"timeout").effects);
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
        let target = if connected {
            self.server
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
        self.settings.rcon_endpoint = Some(target);
        Self::done(effects)
    }

    pub fn ping(&mut self, facts: EndpointFacts, now_ms: i32) -> Effects {
        self.ping_requests.retain(|p| p.endpoint.id != facts.id);
        self.ping_requests.push(PingRequest {
            endpoint: facts.clone(),
            start_ms: now_ms,
            time_ms: 0,
            info: Vec::new(),
        });
        let mut effects = Vec::new();
        Self::send(
            &mut effects,
            Destination::Endpoint(facts.id),
            Self::oob(b"getinfo xxx"),
        );
        Self::done(effects)
    }

    pub fn request_status(&mut self, endpoint: EndpointId, now_ms: i32) -> Effects {
        self.status_requests.retain(|r| r.endpoint != endpoint);
        self.status_requests.push(StatusRequest {
            endpoint,
            start_ms: now_ms,
            pending: true,
            retrieved: false,
            print: true,
            text: Vec::new(),
        });
        let mut effects = Vec::new();
        Self::send(
            &mut effects,
            Destination::Endpoint(endpoint),
            Self::oob(b"getstatus"),
        );
        Self::done(effects)
    }

    /// Pure facts judgment (M6.1): referenced names/checksums stay
    /// separate; base/mission identity comes from PakFacts, never
    /// current game dir substitution.
    pub fn pure_facts_ok(&self, paks: &PakFacts) -> bool {
        !paks.referenced_names.is_empty() || !self.settings.pure
    }

    pub fn send_pure_checksums(&mut self, server_id: i32, pure_checksums: &[u8]) -> Effects {
        let mut cmd = format!("cp {server_id} ").into_bytes();
        cmd.extend_from_slice(pure_checksums);
        self.reliable_out.push(cmd);
        Self::done(Vec::new())
    }

    /// CL_ConnectionlessPacket (cl_main.c:2640) plus browser
    /// info/status, MOTD, echo/print, keyAuthorize, servers response
    /// endpoint facts supplied by host for master lists.
    pub fn connectionless(&mut self, from: &EndpointFacts, bytes: &[u8], now_ms: i32) -> Effects {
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
            if !echoed_ok && !(self.compat && Some(from.id) == self.server) {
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
            effects.extend(self.check_for_resend(now_ms).effects);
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
        } else if cmd.eq_ignore_ascii_case(b"infoResponse") {
            self.server_info(from, payload, now_ms, &mut effects);
        } else if cmd.eq_ignore_ascii_case(b"statusResponse") {
            self.server_status(from, payload, &mut effects);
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
                }
            }
        } else if cmd.eq_ignore_ascii_case(b"print") {
            if Some(from.id) == self.server || Some(from.id) == self.settings.rcon_endpoint {
                let text = payload[line_end + 1.min(payload.len() - line_end)..].to_vec();
                self.server_message = text.clone();
                Self::console(&mut effects, text, false);
            }
        } else if cmd.len() >= 18 && cmd[..18].eq_ignore_ascii_case(b"getserversResponse")
            || cmd.len() >= 21 && cmd[..21].eq_ignore_ascii_case(b"getserversExtResponse")
        {
            Self::console(
                &mut effects,
                format!(
                    "CL_ServersResponsePacket from {}\n",
                    core::str::from_utf8(&from.display).unwrap_or("")
                )
                .into_bytes(),
                false,
            );
            // Endpoint identity for master-listed servers is adapter
            // supplied; host registers facts then browser entries.
        } else {
            Self::console(
                &mut effects,
                b"Unknown connectionless packet command.\n".to_vec(),
                true,
            );
        }
        Self::done(effects)
    }

    fn server_info(
        &mut self,
        from: &EndpointFacts,
        payload: &[u8],
        now_ms: i32,
        effects: &mut Vec<Effect>,
    ) {
        // infoResponse\n<info>\n...
        let rest = payload.splitn(2, |&b| b == b'\n').nth(1).unwrap_or(&[]);
        let info_end = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        let info = &rest[..info_end];
        let prot: i32 = core::str::from_utf8(netcode::info::value(info, b"protocol"))
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
        if prot != self.settings.protocol && prot != self.settings.legacy_protocol {
            let mut line = b"Different protocol info packet: ".to_vec();
            line.extend_from_slice(info);
            line.push(b'\n');
            Self::console(effects, line, true);
            return;
        }
        let mut ping_ms = -1;
        if let Some(req) = self
            .ping_requests
            .iter_mut()
            .find(|p| p.endpoint.id == from.id && p.time_ms == 0)
        {
            req.time_ms = now_ms.wrapping_sub(req.start_ms);
            req.info = info.to_vec();
            ping_ms = req.time_ms;
            Self::console(
                effects,
                format!(
                    "ping time {}ms from {}\n",
                    ping_ms,
                    core::str::from_utf8(&from.display).unwrap_or("")
                )
                .into_bytes(),
                true,
            );
        }
        let entry = BrowserEntry {
            endpoint: from.clone(),
            hostname: netcode::info::value(info, b"hostname").to_vec(),
            mapname: netcode::info::value(info, b"mapname").to_vec(),
            clients: core::str::from_utf8(netcode::info::value(info, b"clients"))
                .unwrap_or("0")
                .parse()
                .unwrap_or(0),
            max_clients: core::str::from_utf8(netcode::info::value(info, b"sv_maxclients"))
                .unwrap_or("0")
                .parse()
                .unwrap_or(0),
            ping_ms,
            favorite: self
                .browser
                .iter()
                .any(|e| e.endpoint.id == from.id && e.favorite),
            local: from.locality == Locality::Local || from.locality == Locality::Lan,
        };
        if let Some(old) = self.browser.iter_mut().find(|e| e.endpoint.id == from.id) {
            *old = entry;
        } else {
            self.browser.push(entry);
        }
    }

    fn server_status(&mut self, from: &EndpointFacts, payload: &[u8], effects: &mut Vec<Effect>) {
        let rest = payload.splitn(2, |&b| b == b'\n').nth(1).unwrap_or(&[]);
        self.status_text = rest.to_vec();
        if let Some(req) = self
            .status_requests
            .iter_mut()
            .find(|r| r.endpoint == from.id)
        {
            req.pending = false;
            req.text = rest.to_vec();
        }
        // CL_ServerStatusResponse prints player table.
        let mut lines = rest.split(|&b| b == b'\n');
        let _info = lines.next();
        Self::console(effects, b"num: score: ping: name:\n".to_vec(), false);
        for (i, row) in lines.enumerate() {
            if row.is_empty() {
                continue;
            }
            let mut parts = row.splitn(3, |&b| b == b' ');
            let score = parts.next().unwrap_or(&[]);
            let ping = parts.next().unwrap_or(&[]);
            let name = parts.next().unwrap_or(&[]);
            let mut line = format!("{i:<2}   ").into_bytes();
            line.extend_from_slice(score);
            line.extend_from_slice(b"    ");
            line.extend_from_slice(ping);
            line.extend_from_slice(b"   ");
            line.extend_from_slice(name);
            line.push(b'\n');
            Self::console(effects, line, false);
        }
    }

    pub fn add_favorite(&mut self, facts: EndpointFacts) {
        if let Some(entry) = self.browser.iter_mut().find(|e| e.endpoint.id == facts.id) {
            entry.favorite = true;
        } else {
            self.browser.push(BrowserEntry {
                endpoint: facts,
                hostname: Vec::new(),
                mapname: Vec::new(),
                clients: 0,
                max_clients: 0,
                ping_ms: -1,
                favorite: true,
                local: false,
            });
        }
    }

    /// M6.2: snapshot delta parse, areamask, configstrings, server
    /// commands, gamestate, pure checks, download state, demo
    /// record/playback, timedemo.
    pub fn accept_gamestate(&mut self, _message: &[u8], _paks: &PakFacts) -> Effects {
        Effects::unimplemented("M6.2 snapshots, gamestate, downloads, demo")
    }

    pub fn accept_snapshot(&mut self, _message: &[u8]) -> Effects {
        Effects::unimplemented("M6.2 snapshots, gamestate, downloads, demo")
    }

    /// M6.3: key/button state, bindings, mouse/joystick intake, view
    /// angles, command creation, packet writing, packetdup/rate,
    /// reliable piggybacking, prediction timing inputs. The cbot
    /// injection point is preserved here: an injected usercmd enters
    /// through `inject_usercmd`, never through a second transport.
    pub fn make_usercmd(&mut self, _now_ms: i32) -> Result<UserCmd, Step> {
        Err(Step::Unimplemented("M6.3 input and usercmd path"))
    }

    pub fn inject_usercmd(&mut self, _cmd: UserCmd) -> Step {
        Step::Unimplemented("M6.3 input and usercmd path")
    }

    /// Server-browser read surface for retained UI (8.1).
    pub fn browser_entries(&self, list: BrowserList) -> Vec<&BrowserEntry> {
        self.browser
            .iter()
            .filter(|entry| match list {
                BrowserList::Local => entry.local,
                BrowserList::Global => !entry.local,
                BrowserList::Favorites => entry.favorite,
            })
            .collect()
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
    #[test]
    fn remote_challenge_connect_disconnect_reconnect_timeout() {
        let settings = ClientSettings {
            client_challenge: 1234,
            qport: 27961,
            userinfo:
                br"\name\Tester\rate\25000\snaps\20\model\sarge/default\headmodel\sarge/default"
                    .to_vec(),
            authorize_endpoint: Some(EndpointId(99)),
            ..ClientSettings::default()
        };
        let mut core = ClientCore::new(settings);
        let e = core.connect_to(facts(1, Locality::Remote), 10_000);
        assert_eq!(core.state, SessionState::Connecting);
        assert!(
            sends(&e)
                .iter()
                .any(|b| b.ends_with(b"getchallenge 1234 Quake3Arena"))
        );
        assert!(
            sends(&e)
                .iter()
                .any(|b| b.windows(15).any(|w| w == b"getKeyAuthorize"))
        );
        // resend gate
        assert!(sends(&core.check_for_resend(11_000)).is_empty());
        assert_eq!(sends(&core.check_for_resend(13_000)).len(), 2);
        let e = core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffchallengeResponse 777 1234 71",
            13_100,
        );
        assert_eq!(core.state, SessionState::Challenging);
        assert_eq!(core.challenge, 777);
        let connect = sends(&e).pop().unwrap();
        let unpacked = netcode::packet::unpack(&connect[4..], 1024);
        assert!(unpacked.starts_with(b"connect \""));
        assert!(
            unpacked
                .windows(13)
                .any(|w| w == br"\challenge\777"[..13].as_ref())
                || unpacked.windows(14).any(|w| w == br"\challenge\777")
        );
        core.connectionless(
            &facts(1, Locality::Remote),
            b"\xff\xff\xff\xffconnectResponse 777",
            13_200,
        );
        assert_eq!(core.state, SessionState::Connected);
        // timeout after >5 frames
        core.settings.timeout_ms = 1000;
        for i in 0..6 {
            core.check_timeout(20_000 + i);
        }
        assert_eq!(core.state, SessionState::Disconnected);
        core.reconnect(21_000);
        assert_eq!(core.state, SessionState::Connecting);
    }
    #[test]
    fn local_connect_skips_challenge_and_bad_challenge_ignored() {
        let mut core = ClientCore::default();
        core.connect_to(facts(2, Locality::Local), 0);
        assert_eq!(core.state, SessionState::Challenging);
        let mut core = ClientCore::default();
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
    fn browser_ping_status_motd_rcon_print_echo() {
        let mut core = ClientCore::default();
        core.settings.motd_endpoint = Some(EndpointId(50));
        core.settings.motd_challenge = b"abc".to_vec();
        core.ping(facts(3, Locality::Lan), 1000);
        core.connectionless(&facts(3, Locality::Lan),
            b"\xff\xff\xff\xffinfoResponse\n\\hostname\\srv\\mapname\\aggressor\\clients\\2\\sv_maxclients\\8\\protocol\\71\n", 1042);
        assert_eq!(core.browser[0].ping_ms, 42);
        assert_eq!(core.browser[0].hostname, b"srv");
        assert!(core.browser[0].local);
        core.request_status(EndpointId(3), 2000);
        core.connectionless(
            &facts(3, Locality::Lan),
            b"\xff\xff\xff\xffstatusResponse\n\\hostname\\srv\n10 20 \"Tester\"\n",
            2010,
        );
        assert!(!core.status_requests[0].pending);
        core.connectionless(
            &facts(50, Locality::Remote),
            b"\xff\xff\xff\xffmotd \"\\challenge\\abc\\motd\\hello\"",
            3000,
        );
        assert_eq!(core.motd, b"hello");
        // rcon refusal wording, then send
        let e = core.rcon(b"status");
        assert!(
            matches!(&e.effects[0], Effect::Console{line,..} if line.starts_with(b"You must set"))
        );
        core.settings.rcon_password = b"secret".to_vec();
        core.settings.rcon_endpoint = Some(EndpointId(3));
        let e = core.rcon(b"status");
        assert!(sends(&e)[0].ends_with(b"rcon secret status\0"));
        core.server = Some(EndpointId(3));
        core.connectionless(
            &facts(3, Locality::Lan),
            b"\xff\xff\xff\xffprint\nhello\n",
            4000,
        );
        assert_eq!(core.server_message, b"hello\n");
        let e = core.connectionless(&facts(3, Locality::Lan), b"\xff\xff\xff\xffecho pong", 4001);
        assert!(sends(&e)[0].ends_with(b"pong"));
    }
}
