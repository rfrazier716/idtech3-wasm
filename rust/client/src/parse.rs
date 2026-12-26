//! M6.2 sequenced-message domain: gamestate, snapshots, server
//! commands, downloads, demo record/playback, timedemo.
//! C spec: cl_parse.c, download/demo legs of cl_main.c. Cgame
//! delivery/first-snapshot/screen stay M6.4; frame lifecycle M6.5.
use super::*;
use netcode::{Reader, TextEnd, entity, player};

pub const MAX_CONFIGSTRINGS: usize = 1024;
pub const MAX_GAMESTATE_CHARS: usize = 16000;
pub const PACKET_BACKUP: i32 = 32;
pub const MAX_PARSE_ENTITIES: i32 = 8192;
pub const MAX_SNAPSHOT_ENTITIES: i32 = 256;
pub const MAX_MSGLEN: usize = 16384;

fn reader(data: &[u8]) -> Reader<'_> {
    Reader {
        data,
        framing: Framing::Compressed,
        bit: 0,
        position: 0,
    }
}
fn text(r: &mut Reader, big: bool) -> Vec<u8> {
    let cap = if big { 8191 } else { 1023 };
    let mut out: Vec<u8> = r.text(TextEnd::Terminator).take(cap).collect();
    // Reader text iterator stops at terminator; if capped, C
    // MSG_ReadString keeps consuming to terminator.
    if out.len() == cap {
        for _ in r.text(TextEnd::Terminator) {}
    }
    out.truncate(cap);
    out
}
fn atoi(v: &[u8]) -> i32 {
    let s = core::str::from_utf8(v).unwrap_or("").trim_start();
    let (sign, digits) = match s.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, s.strip_prefix('+').unwrap_or(s)),
    };
    let mut n: i64 = 0;
    for c in digits.bytes() {
        if !c.is_ascii_digit() {
            break;
        }
        n = n.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    (sign * n).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}
fn info_value(info: &[u8], key: &[u8]) -> Vec<u8> {
    netcode::info::value(info, key).to_vec()
}
fn tokenize(s: &[u8]) -> Vec<Vec<u8>> {
    // Cmd_TokenizeString shape needed by server-command intercepts:
    // whitespace split, double-quoted strings as one token.
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        while i < s.len() && s[i] <= b' ' {
            i += 1;
        }
        if i >= s.len() {
            break;
        }
        if s[i] == b'"' {
            i += 1;
            let start = i;
            while i < s.len() && s[i] != b'"' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
            if i < s.len() {
                i += 1;
            }
        } else {
            let start = i;
            while i < s.len() && s[i] > b' ' {
                i += 1;
            }
            out.push(s[start..i].to_vec());
        }
    }
    out
}

impl ClientCore {
    fn error(effects: &mut Vec<Effect>, reason: Vec<u8>) {
        effects.push(Effect::Error { code: 1, reason });
    }
    pub(crate) fn clear_parse_state(&mut self) {
        // CL_ClearState (cl_main.c:1333) memsets all of cl before
        // gamestate parse: prediction timing, cmd ring, outPackets,
        // viewangles and cgame usercmd value reset with parse state.
        // Without this, map change keeps oldFrameServerTime from the
        // previous map and prediction errors every frame.
        self.server_time_ms = 0;
        self.prediction = PredictionTiming::default();
        self.cmd_number = 0;
        self.cmds.clear();
        self.out_packet_info.clear();
        self.out_packets.clear();
        self.input.view_angles = [0.0; 3];
        self.input.cgame_weapon = 0;
        self.input.cgame_sensitivity = 0.0;
        self.configstrings = alloc::vec![Vec::new(); MAX_CONFIGSTRINGS];
        self.configstrings_generation = self.configstrings_generation.wrapping_add(1);
        self.entity_baselines = alloc::vec![[Word::default(); 52]; 1024];
        self.snapshot_ring = alloc::vec![Snapshot::default(); PACKET_BACKUP as usize];
        self.snap = Snapshot::default();
        self.snap_generation = self.snap_generation.wrapping_add(1);
        self.snapshots.clear();
        self.new_snapshots = false;
        self.parse_entities_num = 0;
        self.parse_entities = alloc::vec![[Word::default(); 52]; MAX_PARSE_ENTITIES as usize];
        self.big_configstring.clear();
        self.mapname.clear();
    }
    fn ensure_parse_state(&mut self) {
        if self.configstrings.len() != MAX_CONFIGSTRINGS
            || self.entity_baselines.len() != 1024
            || self.snapshot_ring.len() != PACKET_BACKUP as usize
        {
            let cs = core::mem::take(&mut self.configstrings);
            self.clear_parse_state();
            for (i, v) in cs.into_iter().enumerate().take(MAX_CONFIGSTRINGS) {
                self.configstrings[i] = v;
            }
        }
    }

    /// CL_ParseServerMessage (cl_parse.c:858): reliable ack long,
    /// opcode loop to svc_EOF. `message` excludes netchan header.
    pub fn parse_server_message(&mut self, message: &[u8], paks: &PakFacts) -> Effects {
        self.ensure_parse_state();
        let mut effects = Vec::new();
        let mut r = reader(message);
        self.reliable_acknowledge = r.long().unwrap_or(-1);
        if self.reliable_acknowledge < self.reliable_sequence - 64 {
            self.reliable_acknowledge = self.reliable_sequence;
        }
        loop {
            if r.position > message.len() {
                Self::error(
                    &mut effects,
                    b"CL_ParseServerMessage: read past end of server message".to_vec(),
                );
                break;
            }
            let cmd = r.byte().map(i32::from).unwrap_or(-1);
            if self.settings.shownet >= 2 {
                let name: &[u8] = match cmd {
                    1 => b"svc_nop",
                    2 => b"svc_gamestate",
                    5 => b"svc_serverCommand",
                    6 => b"svc_download",
                    7 => b"svc_snapshot",
                    8 => b"END OF MESSAGE",
                    9 => b"svc_voipSpeex",
                    10 => b"svc_voipOpus",
                    _ => b"BAD CMD",
                };
                let mut line = format!("{:3}:", r.position.saturating_sub(1)).into_bytes();
                line.extend_from_slice(name);
                if name == b"BAD CMD" {
                    line.extend_from_slice(format!(" {cmd}").as_bytes());
                }
                line.push(b'\n');
                Self::console(&mut effects, line, false);
            }
            match cmd {
                8 => break,
                1 => {}
                5 => self.parse_command_string(&mut r),
                2 => {
                    if !self.parse_gamestate(&mut r, paks, &mut effects) {
                        break;
                    }
                }
                7 => {
                    if !self.parse_snapshot(&mut r, &mut effects) {
                        break;
                    }
                }
                6 => {
                    if !self.parse_download(&mut r, paks, &mut effects) {
                        break;
                    }
                }
                9 => self.skip_voip(&mut r),
                10 => self.parse_voip(&mut r, &mut effects),
                _ => {
                    Self::error(
                        &mut effects,
                        b"CL_ParseServerMessage: Illegible server message".to_vec(),
                    );
                    break;
                }
            }
        }
        Self::done(effects)
    }

    fn parse_voip(&mut self, r: &mut Reader, effects: &mut Vec<Effect>) {
        // E4.5 svc_voipOpus: header cl_parse.c:715-720,
        // payload packetsize bytes, emitted as a value for
        // audio decode and raw-stream settlement.
        let sender = i32::from(r.short().unwrap_or(-1));
        let generation = i32::from(r.byte().unwrap_or(0));
        let sequence = r.long().unwrap_or(0);
        let frames = i32::from(r.byte().unwrap_or(0));
        let packetsize = r.short().unwrap_or(-1);
        let flags = r.take(2) as i32;
        let mut data = Vec::new();
        if packetsize > 0 {
            for _ in 0..packetsize {
                if let Some(b) = r.byte() {
                    data.push(b);
                }
            }
        }
        if sender >= 0 && !data.is_empty() {
            effects.push(Effect::Voice {
                sender,
                generation,
                sequence,
                frames,
                flags,
                data,
            });
        }
    }

    fn skip_voip(&mut self, r: &mut Reader) {
        // Speex wire skip only; reserved opcode. Header shape
        // cl_parse.c:715-720, payload packetsize bytes.
        let _sender = r.short();
        let _generation = r.byte();
        let _sequence = r.long();
        let _frames = r.byte();
        let packetsize = r.short().unwrap_or(-1);
        let _flags = r.take(2);
        if packetsize > 0 {
            for _ in 0..packetsize {
                let _ = r.byte();
            }
        }
    }

    fn parse_command_string(&mut self, r: &mut Reader) {
        let seq = r.long().unwrap_or(-1);
        let s = text(r, false);
        if self.server_command_sequence >= seq {
            return;
        }
        self.server_command_sequence = seq;
        let index = (seq & 63) as usize;
        if self.server_commands.len() < 64 {
            self.server_commands.resize(64, Vec::new());
        }
        self.server_commands[index] = s;
    }

    /// CL_GetServerCommand storage/intercept leg (cl_cgame.c:343).
    /// Returns command for cgame, or None when intercepted/swallowed.
    /// Delivery timing is M6.4; configstring effect is M6.2 state.
    pub fn get_server_command(&mut self, num: i32) -> (Option<Vec<u8>>, Effects) {
        let mut effects = Vec::new();
        if num <= self.server_command_sequence - 64 {
            if self.demo_playing {
                return (None, Self::done(effects));
            }
            Self::error(
                &mut effects,
                b"CL_GetServerCommand: a reliable command was cycled out".to_vec(),
            );
            return (None, Self::done(effects));
        }
        if num > self.server_command_sequence {
            Self::error(
                &mut effects,
                b"CL_GetServerCommand: requested a command not received".to_vec(),
            );
            return (None, Self::done(effects));
        }
        let mut s = self
            .server_commands
            .get((num & 63) as usize)
            .cloned()
            .unwrap_or_default();
        self.last_executed_server_command = num;
        loop {
            let args = tokenize(&s);
            let cmd = args.first().cloned().unwrap_or_default();
            match cmd.as_slice() {
                b"disconnect" => {
                    let reason = if args.len() >= 2 {
                        let mut m = b"Server disconnected - ".to_vec();
                        m.extend_from_slice(&args[1]);
                        m
                    } else {
                        b"Server disconnected".to_vec()
                    };
                    Self::error(&mut effects, reason);
                    return (None, Self::done(effects));
                }
                b"bcs0" => {
                    self.big_configstring = b"cs ".to_vec();
                    self.big_configstring
                        .extend_from_slice(args.get(1).map(Vec::as_slice).unwrap_or(&[]));
                    self.big_configstring.extend_from_slice(b" \"");
                    self.big_configstring
                        .extend_from_slice(args.get(2).map(Vec::as_slice).unwrap_or(&[]));
                    return (None, Self::done(effects));
                }
                b"bcs1" | b"bcs2" => {
                    let piece = args.get(2).cloned().unwrap_or_default();
                    let extra = if cmd == b"bcs2" { 1 } else { 0 };
                    if self.big_configstring.len() + piece.len() + extra >= 8192 {
                        Self::error(&mut effects, b"bcs exceeded BIG_INFO_STRING".to_vec());
                        return (None, Self::done(effects));
                    }
                    self.big_configstring.extend_from_slice(&piece);
                    if cmd == b"bcs1" {
                        return (None, Self::done(effects));
                    }
                    self.big_configstring.push(b'"');
                    s = self.big_configstring.clone();
                    continue;
                }
                b"cs" => {
                    self.configstring_modified(&args, &mut effects);
                    return (Some(s), Self::done(effects));
                }
                b"map_restart" => return (Some(s), Self::done(effects)),
                b"clientLevelShot" => {
                    if !self.settings.local_server {
                        return (None, Self::done(effects));
                    }
                    return (Some(s), Self::done(effects));
                }
                _ => return (Some(s), Self::done(effects)),
            }
        }
    }

    fn configstring_modified(&mut self, args: &[Vec<u8>], effects: &mut Vec<Effect>) {
        self.ensure_parse_state();
        let index = args.get(1).map(|v| atoi(v)).unwrap_or(0);
        if !(0..MAX_CONFIGSTRINGS as i32).contains(&index) {
            Self::error(
                effects,
                format!("CL_ConfigstringModified: bad index {index}").into_bytes(),
            );
            return;
        }
        // Cmd_ArgsFrom(2): everything after "cs <num>", unquoted by
        // tokenizer in C; join remaining tokens with single spaces,
        // preserving a quoted value as one token.
        let value = args[2.min(args.len())..].join(&b' ');
        if self.configstrings[index as usize] == value {
            return;
        }
        let total: usize = self
            .configstrings
            .iter()
            .enumerate()
            .map(|(i, v)| {
                if i == index as usize {
                    value.len()
                } else {
                    v.len()
                }
            })
            .filter(|len| *len > 0)
            .map(|len| len + 1)
            .sum::<usize>()
            + 1;
        if total > MAX_GAMESTATE_CHARS {
            Self::error(effects, b"MAX_GAMESTATE_CHARS exceeded".to_vec());
            return;
        }
        self.configstrings[index as usize] = value;
        self.configstrings_generation = self.configstrings_generation.wrapping_add(1);
        if index == 1 {
            self.system_info_changed(effects, false);
        }
    }

    fn system_info_changed(&mut self, effects: &mut Vec<Effect>, capture_old_game: bool) {
        self.ensure_parse_state();
        self.systeminfo = self.configstrings[1].clone();
        self.server_id = atoi(&info_value(&self.systeminfo, b"sv_serverid"));
        if self.demo_playing {
            return;
        }
        self.cheat_server = atoi(&info_value(&self.systeminfo, b"sv_cheats")) != 0;
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::InstallPurePaks {
                loaded_sums: info_value(&self.systeminfo, b"sv_paks"),
                loaded_names: info_value(&self.systeminfo, b"sv_pakNames"),
                referenced_sums: info_value(&self.systeminfo, b"sv_referencedPaks"),
                referenced_names: info_value(&self.systeminfo, b"sv_referencedPakNames"),
            },
        });
        self.pure_server = atoi(&info_value(&self.systeminfo, b"sv_pure")) != 0;
        // Retained cvar store leg (cl_parse.c:392-438): fs_game,
        // sv_pure, pmove_*, server-created cvars, cheat state and
        // cl_connectedToPureServer live in retained store until 8.1.
        // Emitted after InstallPurePaks in C order; retained leg
        // re-installs same pak lists idempotently.
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::SystemInfo {
                info: self.systeminfo.clone(),
                capture_old_game,
            },
        });
        // fs_game handling + disallowed-cvar warnings: cvar store is
        // 8.1, domain records the observable warning/fs_game value.
        // Info_NextPair shape: leading backslash, then key/value
        // pairs; an empty key ends the scan (cl_parse.c:392-430).
        let mut game_set = false;
        let fields: Vec<&[u8]> = self.systeminfo.split(|&b| b == b'\\').collect();
        let fields = if fields.first().is_some_and(|f| f.is_empty()) {
            &fields[1..]
        } else {
            &fields[..]
        };
        for pair in fields.chunks(2) {
            if pair.len() < 2 || pair[0].is_empty() {
                break;
            }
            let (key, value) = (pair[0], pair[1]);
            if key.eq_ignore_ascii_case(b"fs_game") {
                // FS_InvalidGameDir (files.c:3138): exactly "." or
                // "..", or any '/' or '\\'. A dotted name like
                // baseoa.v2 is valid.
                if value == b"." || value == b".." || value.iter().any(|&b| b == b'/' || b == b'\\')
                {
                    // Retained leg prints the C warning once.
                    continue;
                }
                game_set = true;
                self.settings.fs_game = value.to_vec();
            }
        }
        if !game_set {
            self.settings.fs_game.clear();
        }
    }

    fn parse_server_info(&mut self) {
        self.ensure_parse_state();
        self.serverinfo = self.configstrings[0].clone();
        self.sv_allow_download = atoi(&info_value(&self.serverinfo, b"sv_allowDownload"));
        self.sv_dl_url = info_value(&self.serverinfo, b"sv_dlURL");
        self.mapname = info_value(&self.serverinfo, b"mapname");
    }

    fn parse_gamestate(
        &mut self,
        r: &mut Reader,
        paks: &PakFacts,
        effects: &mut Vec<Effect>,
    ) -> bool {
        self.connect_packet_count = 0;
        self.clear_parse_state();
        self.server_command_sequence = r.long().unwrap_or(-1);
        let mut data_count = 1usize;
        loop {
            let cmd = r.byte().map(i32::from).unwrap_or(-1);
            match cmd {
                8 => break,
                3 => {
                    let i = r.short().map(i32::from).unwrap_or(-1);
                    if !(0..MAX_CONFIGSTRINGS as i32).contains(&i) {
                        Self::error(effects, b"configstring > MAX_CONFIGSTRINGS".to_vec());
                        return false;
                    }
                    let s = text(r, true);
                    if s.len() + 1 + data_count > MAX_GAMESTATE_CHARS {
                        Self::error(effects, b"MAX_GAMESTATE_CHARS exceeded".to_vec());
                        return false;
                    }
                    data_count += s.len() + 1;
                    self.configstrings[i as usize] = s;
                    self.configstrings_generation = self.configstrings_generation.wrapping_add(1);
                }
                4 => {
                    let newnum = r.take(10);
                    let null = [Word::default(); 52];
                    let mut state = null;
                    let num =
                        abi::EntityNum::new(newnum as i32, 1024).unwrap_or(abi::EntityNum::NONE);
                    let _ = entity::read(r, num, &mut state);
                    // entity::read consumes removal/changed flags; baseline
                    // wire is delta vs nullstate with number included by
                    // MSG_WriteDeltaEntity force — see progress note.
                    self.entity_baselines[newnum as usize] = state;
                }
                _ => {
                    Self::error(effects, b"CL_ParseGamestate: bad command byte".to_vec());
                    return false;
                }
            }
        }
        self.client_num = r.long().unwrap_or(-1);
        self.checksum_feed = r.long().unwrap_or(-1);
        self.parse_server_info();
        self.system_info_changed(effects, true);
        if self.settings.auto_record_demo && self.demo_recording {
            effects.extend(self.stop_record().effects);
        }
        effects.push(Effect::RestartFilesystem {
            checksum_feed: self.checksum_feed,
            conditional: true,
        });
        if self.defer_download_init {
            effects.push(Effect::Lifecycle {
                call: LifecycleCall::InitDownloads,
            });
        } else {
            self.init_downloads(paks, effects);
        }
        true
    }

    /// Scaffold entry: one gamestate-bearing server message.
    pub fn accept_gamestate(&mut self, message: &[u8], paks: &PakFacts) -> Effects {
        self.parse_server_message(message, paks)
    }
    /// Scaffold entry: one snapshot-bearing server message.
    pub fn accept_snapshot(&mut self, message: &[u8]) -> Effects {
        self.parse_server_message(message, &PakFacts::default())
    }

    fn parse_snapshot(&mut self, r: &mut Reader, effects: &mut Vec<Effect>) -> bool {
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::ClearPausedModified,
        });
        self.ensure_parse_state();
        let mut new_snap = Snapshot {
            server_command_num: self.server_command_sequence,
            ..Snapshot::default()
        };
        new_snap.summary.server_time_ms = r.long().unwrap_or(-1);
        // cl.serverTime is prediction time (CL_SetCGameTime,
        // cl_cgame.c:1129), never assigned by snapshot parse;
        // overwriting it here made usercmd times snap-exact and
        // erased the adjust-time-delta drift.
        new_snap.summary.message_num = self.server_message_sequence;
        let delta_byte = r.byte().map(i32::from).unwrap_or(-1);
        new_snap.summary.delta_num = if delta_byte == 0 {
            -1
        } else {
            new_snap.summary.message_num - delta_byte
        };
        new_snap.snap_flags = r.byte().map(i32::from).unwrap_or(-1);
        let mut old: Option<Snapshot> = None;
        if new_snap.summary.delta_num <= 0 {
            new_snap.summary.valid = true;
            self.demo_waiting = false;
        } else {
            let slot = self.snapshot_ring[(new_snap.summary.delta_num & 31) as usize].clone();
            if !slot.summary.valid {
                Self::console(
                    effects,
                    b"Delta from invalid frame (not supposed to happen!).\n".to_vec(),
                    false,
                );
            } else if slot.summary.message_num != new_snap.summary.delta_num {
                Self::console(effects, b"Delta frame too old.\n".to_vec(), false);
            } else if self.parse_entities_num - slot.parse_entities_num
                > MAX_PARSE_ENTITIES - MAX_SNAPSHOT_ENTITIES
            {
                Self::console(
                    effects,
                    b"Delta parseEntitiesNum too old.\n".to_vec(),
                    false,
                );
            } else {
                new_snap.summary.valid = true;
            }
            old = Some(slot);
        }
        let len = r.byte().map(usize::from).unwrap_or(0);
        if len > 32 {
            Self::error(
                effects,
                format!("CL_ParseSnapshot: Invalid size {len} for areamask").into_bytes(),
            );
            return false;
        }
        new_snap.areamask_len = len;
        for slot in new_snap.areamask.iter_mut().take(len) {
            *slot = r.byte().unwrap_or(0);
        }
        new_snap.player = old
            .as_ref()
            .map(|o| o.player)
            .unwrap_or([Word::default(); 117]);
        let _ = player::read(r, &mut new_snap.player);
        // Packet entities merge-walk.
        new_snap.parse_entities_num = self.parse_entities_num;
        let old_entities: Vec<EntityState> =
            old.as_ref().map(|o| o.entities.clone()).unwrap_or_default();
        let mut old_index = 0usize;
        let old_num = |idx: usize, list: &[EntityState]| -> i32 {
            list.get(idx).map(|e| e[0].as_u32() as i32).unwrap_or(99999)
        };
        loop {
            let newnum = r.take(10) as i32;
            if newnum == 1023 {
                break;
            }
            if r.position > r.data.len() {
                Self::error(effects, b"CL_ParsePacketEntities: end of message".to_vec());
                return false;
            }
            while old_num(old_index, &old_entities) < newnum {
                let state = old_entities[old_index];
                self.push_parse_entity(&mut new_snap, state);
                old_index += 1;
            }
            if old_num(old_index, &old_entities) == newnum {
                let mut state = old_entities[old_index];
                let num = abi::EntityNum::new(newnum, 1024).unwrap_or(abi::EntityNum::NONE);
                let _ = entity::read(r, num, &mut state);
                self.push_parse_entity(&mut new_snap, state);
                old_index += 1;
                continue;
            }
            // delta from baseline
            let mut state = self.entity_baselines[newnum as usize];
            let num = abi::EntityNum::new(newnum, 1024).unwrap_or(abi::EntityNum::NONE);
            let _ = entity::read(r, num, &mut state);
            self.push_parse_entity(&mut new_snap, state);
        }
        while old_num(old_index, &old_entities) != 99999 {
            let state = old_entities[old_index];
            self.push_parse_entity(&mut new_snap, state);
            old_index += 1;
        }
        if !new_snap.summary.valid {
            return true;
        }
        let mut old_message_num = self.snap.summary.message_num + 1;
        if new_snap.summary.message_num - old_message_num >= PACKET_BACKUP {
            old_message_num = new_snap.summary.message_num - (PACKET_BACKUP - 1);
        }
        while old_message_num < new_snap.summary.message_num {
            self.snapshot_ring[(old_message_num & 31) as usize]
                .summary
                .valid = false;
            old_message_num += 1;
        }
        new_snap.ping = 999;
        let command_time = new_snap.player[0].as_i32();
        for i in 0..PACKET_BACKUP {
            let packet_num = (self.outgoing.sequence - 1 - i) & 31;
            if let Some(&(server_time, realtime)) = self.out_packets.get(packet_num as usize)
                && command_time >= server_time
            {
                new_snap.ping = self.realtime_ms - realtime;
                break;
            }
        }
        self.snap = new_snap.clone();
        self.snap_generation = self.snap_generation.wrapping_add(1);
        self.snapshot_ring[(new_snap.summary.message_num & 31) as usize] = new_snap.clone();
        self.snapshots = self.snapshot_ring.iter().map(|s| s.summary).collect();
        if self.settings.shownet == 3 {
            Self::console(
                effects,
                format!(
                    "   snapshot:{}  delta:{}  ping:{}\n",
                    new_snap.summary.message_num, new_snap.summary.delta_num, new_snap.ping
                )
                .into_bytes(),
                false,
            );
        }
        self.new_snapshots = true;
        true
    }
    fn push_parse_entity(&mut self, snap: &mut Snapshot, state: EntityState) {
        if state[0].as_u32() == 1023 {
            return;
        }
        if self.parse_entities.len() != MAX_PARSE_ENTITIES as usize {
            self.parse_entities = alloc::vec![[Word::default(); 52]; MAX_PARSE_ENTITIES as usize];
        }
        self.parse_entities[(self.parse_entities_num & (MAX_PARSE_ENTITIES - 1)) as usize] = state;
        self.parse_entities_num += 1;
        snap.entities.push(state);
    }

    /// CL_GetSnapshot export leg (cl_cgame.c:205); trap routing M6.4.
    pub fn get_snapshot(&self, num: i32) -> (Option<Snapshot>, Effects) {
        let mut effects = Vec::new();
        if num > self.snap.summary.message_num {
            Self::error(
                &mut effects,
                b"CL_GetSnapshot: snapshotNumber > cl.snapshot.messageNum".to_vec(),
            );
            return (None, Self::done(effects));
        }
        if self.snap.summary.message_num - num >= PACKET_BACKUP {
            return (None, Self::done(effects));
        }
        let slot = &self.snapshot_ring[(num & 31) as usize];
        if !slot.summary.valid {
            return (None, Self::done(effects));
        }
        if self.parse_entities_num - slot.parse_entities_num >= MAX_PARSE_ENTITIES {
            return (None, Self::done(effects));
        }
        let mut out = slot.clone();
        if out.entities.len() > 256 {
            Self::console(
                &mut effects,
                format!(
                    "CL_GetSnapshot: truncated {} entities to 256\n",
                    out.entities.len()
                )
                .into_bytes(),
                true,
            );
            out.entities.truncate(256);
        }
        (Some(out), Self::done(effects))
    }

    // ---- downloads ----
    pub fn init_downloads_now(&mut self, paks: &PakFacts) -> Effects {
        let mut e = Vec::new();
        self.init_downloads(paks, &mut e);
        Self::done(e)
    }
    pub fn next_download_now(&mut self, paks: &PakFacts) -> Effects {
        let mut e = Vec::new();
        self.next_download(paks, &mut e);
        Self::done(e)
    }
    pub fn download_create_failed(&mut self, paks: &PakFacts) -> Effects {
        let mut effects = Vec::new();
        // Remove nextdl queued before host create result was known.
        if let Some(pos) = self
            .reliable_out
            .iter()
            .rposition(|(_, t)| t.starts_with(b"nextdl "))
        {
            self.reliable_out.remove(pos);
        }
        let mut line = b"Could not create ".to_vec();
        line.extend_from_slice(&self.download_temp_name);
        line.push(b'\n');
        Self::console(&mut effects, line, false);
        effects.extend(self.add_reliable_command(b"stopdl", false).effects);
        let mut facts = paks.clone();
        facts.download_checksum_ok = false;
        self.next_download(&facts, &mut effects);
        Self::done(effects)
    }
    pub fn demo_create_failed(&mut self) -> Effects {
        self.demo_recording = false;
        self.sp_demo_recording = false;
        self.demo = DemoState::None;
        Self::done(alloc::vec![Effect::Console {
            line: b"ERROR: couldn't open.\n".to_vec(),
            developer: false
        }])
    }
    fn init_downloads(&mut self, paks: &PakFacts, effects: &mut Vec<Effect>) {
        if self.settings.allow_download & 1 == 0 {
            if !paks.missing_files.is_empty() {
                let mut line =
                    b"\nWARNING: You are missing some files referenced by the server:\n".to_vec();
                line.extend_from_slice(&paks.missing_files);
                line.extend_from_slice(b"You might not be able to join the game\nGo to the setting menu to turn on autodownload, or get the file elsewhere\n\n");
                Self::console(effects, line, false);
            }
            self.downloads_complete(paks, effects);
            return;
        }
        if !paks.download_list.is_empty() {
            let mut line = b"Need paks: ".to_vec();
            line.extend_from_slice(&paks.download_list);
            line.push(b'\n');
            Self::console(effects, line, false);
            self.state = SessionState::Connected;
            self.download_temp_name.clear();
            self.download_name.clear();
            self.download_list = paks.download_list.clone();
            self.next_download(paks, effects);
            return;
        }
        self.downloads_complete(paks, effects);
    }

    fn downloads_complete(&mut self, _paks: &PakFacts, effects: &mut Vec<Effect>) {
        if self.download_restart {
            self.download_restart = false;
            effects.push(Effect::RestartFilesystem {
                checksum_feed: self.checksum_feed,
                conditional: false,
            });
            effects.extend(self.add_reliable_command(b"donedl", false).effects);
            return;
        }
        self.state = SessionState::Loading;
        // CL_DownloadsComplete (cl_main.c:2154): CL_FlushMemory
        // clears client memory and restarts hunk users before
        // CL_InitCGame loads the level.
        effects.push(Effect::Lifecycle {
            call: crate::LifecycleCall::FlushMemory,
        });
        effects.push(Effect::LoadLevel {
            mapname: self.mapname.clone(),
            checksum_feed: self.checksum_feed,
            client_num: self.client_num,
        });
        // Host leg after LoadLevel (cl_main.c:2159-2164):
        // CL_SendPureChecksums with fresh post-init pak facts,
        // then three CL_WritePacket. Eager writes here would
        // consume outgoing sequence numbers for packets never
        // sent in C order.
    }

    fn next_download(&mut self, paks: &PakFacts, effects: &mut Vec<Effect>) {
        if !self.download_name.is_empty() && !paks.download_checksum_ok {
            let mut reason = b"Incorrect checksum for file: ".to_vec();
            reason.extend_from_slice(&self.download_name);
            Self::error(effects, reason);
            return;
        }
        self.download_temp_name.clear();
        self.download_name.clear();
        self.download = DownloadState::Idle;
        if self.download_list.is_empty() {
            self.downloads_complete(paks, effects);
            return;
        }
        let list = self.download_list.clone();
        let body = if list.first() == Some(&b'@') {
            &list[1..]
        } else {
            &list[..]
        };
        let Some(first) = body.iter().position(|&b| b == b'@') else {
            self.downloads_complete(paks, effects);
            return;
        };
        let remote = body[..first].to_vec();
        let rest = &body[first + 1..];
        let (local, remainder) = match rest.iter().position(|&b| b == b'@') {
            Some(second) => (rest[..second].to_vec(), rest[second..].to_vec()),
            None => (rest.to_vec(), Vec::new()),
        };
        if self.settings.allow_download & 4 != 0 {
            Self::error(
                effects,
                format!(
                    "UDP Downloads are disabled on your client. (cl_allowDownload is {})",
                    self.settings.allow_download
                )
                .into_bytes(),
            );
            return;
        }
        // CL_InitDownload + CL_BeginDownload (UDP; HTTP off in product).
        self.download_name = local.clone();
        self.download_temp_name = local.clone();
        self.download_temp_name.extend_from_slice(b".tmp");
        self.download_block = 0;
        self.download_count = 0;
        self.download_size = 0;
        self.download_open = false;
        self.download = DownloadState::Requested { name: local };
        let mut cmd = b"download ".to_vec();
        cmd.extend_from_slice(&remote);
        effects.extend(self.add_reliable_command(&cmd, false).effects);
        self.download_restart = true;
        self.download_list = remainder;
    }

    fn parse_download(
        &mut self,
        r: &mut Reader,
        paks: &PakFacts,
        effects: &mut Vec<Effect>,
    ) -> bool {
        if self.download_temp_name.is_empty() {
            Self::console(
                effects,
                b"Server sending download, but no download was requested\n".to_vec(),
                false,
            );
            effects.extend(self.add_reliable_command(b"stopdl", false).effects);
            return true; // payload unconsumed, as C
        }
        let block = r.short().map(|v| v as u16).unwrap_or(0);
        if block == 0 && self.download_block == 0 {
            self.download_size = r.long().unwrap_or(-1);
            if self.download_size < 0 {
                let reason = text(r, false);
                Self::error(effects, reason);
                return false;
            }
        }
        let size = r.short().map(i32::from).unwrap_or(-1);
        if !(0..=MAX_MSGLEN as i32).contains(&size) {
            Self::error(
                effects,
                format!("CL_ParseDownload: Invalid size {size} for download chunk").into_bytes(),
            );
            return false;
        }
        let mut data = Vec::with_capacity(size as usize);
        for _ in 0..size {
            data.push(r.byte().unwrap_or(0));
        }
        if (self.download_block & 0xffff) as u16 != block {
            Self::console(
                effects,
                format!(
                    "CL_ParseDownload: Expected block {}, got {}\n",
                    self.download_block & 0xffff,
                    block
                )
                .into_bytes(),
                true,
            );
            return true;
        }
        if !self.download_open {
            if !paks.download_create_ok {
                let mut line = b"Could not create ".to_vec();
                line.extend_from_slice(&self.download_temp_name);
                line.push(b'\n');
                Self::console(effects, line, false);
                effects.extend(self.add_reliable_command(b"stopdl", false).effects);
                // CL_NextDownload checksum-checks the failed name:
                // a missing zip compares false (files.c:2161), so C
                // drops with Incorrect checksum. Mirror that.
                let mut facts = paks.clone();
                facts.download_checksum_ok = false;
                self.next_download(&facts, effects);
                return true;
            }
            effects.push(Effect::FileCreate {
                path: self.download_temp_name.clone(),
            });
            self.download_open = true;
        }
        if size > 0 {
            effects.push(Effect::FileAppend {
                path: self.download_temp_name.clone(),
                bytes: data,
            });
        }
        let cmd = format!("nextdl {}", self.download_block);
        effects.extend(self.add_reliable_command(cmd.as_bytes(), false).effects);
        self.download_block += 1;
        self.download_count += size;
        self.download = DownloadState::Receiving {
            name: self.download_name.clone(),
            received: self.download_count as u32,
            total: self.download_size.max(0) as u32,
        };
        if size == 0 {
            if self.download_open {
                effects.push(Effect::FileClose {
                    path: self.download_temp_name.clone(),
                });
                effects.push(Effect::FileRename {
                    from: self.download_temp_name.clone(),
                    to: self.download_name.clone(),
                });
                self.download_open = false;
            }
            self.download = DownloadState::Complete {
                name: self.download_name.clone(),
            };
            effects.extend(self.write_packet().effects);
            effects.extend(self.write_packet().effects);
            if self.defer_download_init {
                // Checksum fact is only true after the rename
                // effect settles in the host (cl_main.c:2252-2256).
                effects.push(Effect::Lifecycle {
                    call: crate::LifecycleCall::NextDownload,
                });
            } else {
                self.next_download(paks, effects);
            }
        }
        true
    }

    // ---- demo ----
    fn demo_gamestate_message(&self) -> Vec<u8> {
        let mut buffer = alloc::vec![0u8; MAX_MSGLEN];
        let size = {
            let mut w = Writer {
                data: &mut buffer,
                framing: Framing::Compressed,
                bit: 0,
                size: 0,
                overflowed: false,
            };
            w.put(self.reliable_sequence as u32, 32);
            w.put(2, 8);
            w.put(self.server_command_sequence as u32, 32);
            for (i, cs) in self.configstrings.iter().enumerate() {
                if cs.is_empty() {
                    continue;
                }
                w.put(3, 8);
                w.put(i as u32, 16);
                w.text(cs);
            }
            let null = [Word::default(); 52];
            for ent in &self.entity_baselines {
                if ent[0].as_u32() == 0 {
                    continue;
                }
                w.put(4, 8);
                entity::write(
                    &mut w,
                    abi::EntityNum::new(ent[0].as_i32(), 1024).unwrap_or(abi::EntityNum::NONE),
                    &null,
                    ent,
                    true,
                );
            }
            w.put(8, 8);
            w.put(self.client_num as u32, 32);
            w.put(self.checksum_feed as u32, 32);
            w.put(8, 8);
            w.size
        };
        buffer.truncate(size);
        buffer
    }

    /// CL_Record_f domain leg. `name` None = auto demoNNNN supplied
    /// by host existence scan in settings-independent argument.
    pub fn start_record(&mut self, name: Option<&[u8]>, paks: &PakFacts) -> Effects {
        let mut effects = Vec::new();
        if self.demo_recording {
            if !self.sp_demo_recording {
                Self::console(&mut effects, b"Already recording.\n".to_vec(), false);
            }
            return Self::done(effects);
        }
        if self.state != SessionState::Active {
            Self::console(
                &mut effects,
                b"You must be in a level to record.\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        if self.settings.local_server
            && !self.settings.synchronous_clients
            && !self.settings.auto_record_demo
        {
            Self::console(
                &mut effects,
                b"^3WARNING: You should set 'g_synchronousClients 1' for smoother demo recording\n"
                    .to_vec(),
                false,
            );
        }
        let demo_name = name
            .map(|n| n[..n.len().min(63)].to_vec())
            .unwrap_or_else(|| b"demo0000".to_vec());
        let protocol = if self.compat && self.settings.legacy_protocol > 0 {
            self.settings.legacy_protocol
        } else {
            self.settings.protocol
        };
        let mut file = b"demos/".to_vec();
        file.extend_from_slice(&demo_name);
        file.extend_from_slice(format!(".dm_{protocol}").as_bytes());
        let mut line = b"recording to ".to_vec();
        line.extend_from_slice(&file);
        line.extend_from_slice(b".\n");
        Self::console(&mut effects, line, false);
        if !paks.demo_open_ok {
            Self::console(&mut effects, b"ERROR: couldn't open.\n".to_vec(), false);
            return Self::done(effects);
        }
        effects.push(Effect::FileCreate { path: file.clone() });
        self.demo_recording = true;
        self.sp_demo_recording = self.settings.ui_record_sp_demo;
        self.demo_name = demo_name.clone();
        self.demo_file = file;
        self.demo = DemoState::Recording { name: demo_name };
        self.demo_waiting = true;
        let message = self.demo_gamestate_message();
        let mut record = Vec::new();
        record.extend_from_slice(&(self.server_message_sequence - 1).to_le_bytes());
        record.extend_from_slice(&(message.len() as i32).to_le_bytes());
        record.extend_from_slice(&message);
        effects.push(Effect::FileAppend {
            path: self.demo_file.clone(),
            bytes: record,
        });
        Self::done(effects)
    }

    pub fn stop_record(&mut self) -> Effects {
        let mut effects = Vec::new();
        if !self.demo_recording {
            Self::console(&mut effects, b"Not recording a demo.\n".to_vec(), false);
            return Self::done(effects);
        }
        let mut tail = Vec::new();
        tail.extend_from_slice(&(-1i32).to_le_bytes());
        tail.extend_from_slice(&(-1i32).to_le_bytes());
        effects.push(Effect::FileAppend {
            path: self.demo_file.clone(),
            bytes: tail,
        });
        effects.push(Effect::FileClose {
            path: self.demo_file.clone(),
        });
        self.demo_recording = false;
        self.sp_demo_recording = false;
        self.demo = DemoState::None;
        Self::console(&mut effects, b"Stopped demo.\n".to_vec(), false);
        Self::done(effects)
    }

    /// CL_WriteDemoMessage: seq + len + payload minus header.
    pub fn record_demo_message(&mut self, message: &[u8]) -> Effects {
        let mut effects = Vec::new();
        if self.demo_recording && !self.demo_waiting {
            let mut record = Vec::new();
            record.extend_from_slice(&self.server_message_sequence.to_le_bytes());
            record.extend_from_slice(&(message.len() as i32).to_le_bytes());
            record.extend_from_slice(message);
            effects.push(Effect::FileAppend {
                path: self.demo_file.clone(),
                bytes: record,
            });
        }
        Self::done(effects)
    }

    /// CL_PlayDemo_f domain leg; host supplies file existence/open
    /// via `opened` and feeds bytes with feed_demo. Domain/host
    /// boundary, exact: the host owns the filesystem walk —
    /// CL_WalkDemoExt (cl_main.c:995-1045) tries the legacy
    /// protocol name, then the current protocol, then
    /// `demo_protocols` {67, 66} (common.c:36-37) skipping ones
    /// already tried, printing `Demo file:`/`Not found:` per try,
    /// and on an unsupported `.dm_<proto>` extension the host
    /// retries the walk with the extension stripped
    /// (cl_main.c:1115-1136). The host passes the protocol of the
    /// file it actually opened; the domain owns only the
    /// `Protocol <n> not supported for demos` line
    /// (cl_main.c:1119) and the playback state for that file. The
    /// domain never opens, stats, or names a demo file itself.
    pub fn start_demo_playback(&mut self, arg: &[u8], opened: bool, protocol: i32) -> Effects {
        let mut effects = Vec::new();
        let arg = &arg[..arg.len().min(255)];
        // Extension protocol check.
        if let Some(dot) = arg.iter().rposition(|&b| b == b'.') {
            let ext = &arg[dot + 1..];
            if ext.len() > 3 && ext[..3].eq_ignore_ascii_case(b"dm_") {
                let proto = atoi(&ext[3..]);
                if ![67, 66].contains(&proto)
                    && proto != self.settings.protocol
                    && !(self.settings.legacy_protocol > 0
                        && proto == self.settings.legacy_protocol)
                {
                    Self::console(
                        &mut effects,
                        format!("Protocol {proto} not supported for demos\n").into_bytes(),
                        false,
                    );
                }
            }
        }
        if !opened {
            let mut reason = b"couldn't open demos/".to_vec();
            reason.extend_from_slice(arg);
            Self::error(&mut effects, reason);
            return Self::done(effects);
        }
        self.demo_name = arg.to_vec();
        self.demo_file = b"demos/".to_vec();
        self.demo_file.extend_from_slice(arg);
        self.state = SessionState::Connected;
        self.demo_playing = true;
        self.compat =
            self.settings.legacy_protocol > 0 && protocol <= self.settings.legacy_protocol;
        self.demo = if self.settings.timedemo {
            DemoState::Timedemo {
                name: arg.to_vec(),
                frames: 0,
            }
        } else {
            DemoState::Playing {
                name: arg.to_vec(),
                time_ms: 0,
            }
        };
        self.demo_buffer.clear();
        self.first_demo_frame_skipped = false;
        Self::done(effects)
    }

    /// Feed demo file bytes; parse complete records. `eof` = host
    /// read returned short at file end.
    pub fn feed_demo(&mut self, bytes: &[u8], eof: bool, now_ms: i32, paks: &PakFacts) -> Effects {
        let now_ms = self.observe_time(now_ms);
        let mut effects = Vec::new();
        self.demo_buffer.extend_from_slice(bytes);
        loop {
            if self.demo_buffer.len() < 8 {
                if eof && self.demo_playing {
                    effects.extend(self.demo_completed(now_ms).effects);
                }
                break;
            }
            let seq = i32::from_le_bytes(self.demo_buffer[0..4].try_into().unwrap());
            let len = i32::from_le_bytes(self.demo_buffer[4..8].try_into().unwrap());
            if len == -1 {
                self.demo_buffer.drain(..8);
                effects.extend(self.demo_completed(now_ms).effects);
                break;
            }
            if len > MAX_MSGLEN as i32 {
                Self::error(
                    &mut effects,
                    b"CL_ReadDemoMessage: demoMsglen > MAX_MSGLEN".to_vec(),
                );
                break;
            }
            if len < 0 {
                Self::console(&mut effects, b"Demo file was truncated.\n".to_vec(), false);
                effects.extend(self.demo_completed(now_ms).effects);
                break;
            }
            if self.demo_buffer.len() < 8 + len as usize {
                if eof {
                    Self::console(&mut effects, b"Demo file was truncated.\n".to_vec(), false);
                    effects.extend(self.demo_completed(now_ms).effects);
                }
                break;
            }
            let message: Vec<u8> = self.demo_buffer.drain(..8 + len as usize).skip(8).collect();
            self.server_message_sequence = seq;
            self.last_packet_ms = now_ms;
            effects.extend(self.parse_server_message(&message, paks).effects);
            if !self.demo_playing {
                break;
            }
        }
        Self::done(effects)
    }

    /// Timedemo frame accounting (cl_cgame.c:1164-1195).
    pub fn timedemo_frame(&mut self, now_ms: i32) -> i32 {
        if !self.settings.timedemo {
            return self.server_time_ms;
        }
        if self.timedemo.start_ms == 0 {
            self.timedemo.start_ms = now_ms;
            self.timedemo.last_frame_ms = now_ms;
            self.timedemo.min_duration = i32::MAX;
            self.timedemo.max_duration = 0;
            // base_time_ms set at first snapshot (cl_cgame.c:1011)
        }
        let duration = now_ms - self.timedemo.last_frame_ms;
        self.timedemo.last_frame_ms = now_ms;
        if self.timedemo.frames > 0 {
            self.timedemo.max_duration = self.timedemo.max_duration.max(duration);
            self.timedemo.min_duration = self.timedemo.min_duration.min(duration);
            let idx = ((self.timedemo.frames - 1) % 4096) as usize;
            if self.timedemo.durations.len() <= idx {
                self.timedemo.durations.resize(idx + 1, 0);
            }
            self.timedemo.durations[idx] = duration.clamp(0, 255) as u8;
        }
        self.timedemo.frames += 1;
        if let DemoState::Timedemo { frames, .. } = &mut self.demo {
            *frames = self.timedemo.frames as u32;
        }
        self.timedemo.base_time_ms + self.timedemo.frames * 50
    }

    pub fn next_demo(&mut self) -> Effects {
        let mut effects = Vec::new();
        if self.settings.next_demo.is_empty() {
            return Self::done(effects);
        }
        let next = core::mem::take(&mut self.settings.next_demo);
        let mut line = b"CL_NextDemo: ".to_vec();
        line.extend_from_slice(&next);
        line.push(b'\n');
        Self::console(&mut effects, line, true);
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::ClearNextDemo,
        });
        effects.push(Effect::Lifecycle {
            call: LifecycleCall::RunCommand {
                command: next,
                execute_now: true,
            },
        });
        Self::done(effects)
    }
    pub fn start_demo_loop(&mut self) -> Effects {
        self.input.catcher = 0;
        Self::done(alloc::vec![Effect::Lifecycle {
            call: LifecycleCall::RunCommand {
                command: b"d1".to_vec(),
                execute_now: false
            }
        }])
    }
    pub fn demo_completed(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        if self.settings.timedemo {
            let time = now_ms - self.timedemo.start_ms;
            if time > 0 && self.timedemo.frames > 0 {
                let num = (self.timedemo.frames - 1).clamp(0, 4096) as usize;
                let durations = &self.timedemo.durations[..num.min(self.timedemo.durations.len())];
                let mean = if durations.is_empty() {
                    0.0
                } else {
                    durations.iter().map(|&d| f64::from(d)).sum::<f64>() / durations.len() as f64
                };
                let variance = if durations.is_empty() {
                    0.0
                } else {
                    durations
                        .iter()
                        .map(|&d| {
                            let x = f64::from(d) - mean;
                            x * x
                        })
                        .sum::<f64>()
                        / durations.len() as f64
                };
                let line = format!(
                    "{} frames {:.1} seconds {:.1} fps {}.0/{:.1}/{}.0/{:.1} ms\n",
                    self.timedemo.frames,
                    f64::from(time) / 1000.0,
                    f64::from(self.timedemo.frames) * 1000.0 / f64::from(time),
                    self.timedemo.min_duration,
                    f64::from(time) / f64::from(self.timedemo.frames),
                    self.timedemo.max_duration,
                    {
                        let mut g = if variance > 1.0 { variance } else { 1.0 };
                        for _ in 0..40 {
                            g = 0.5 * (g + variance / g);
                        }
                        if variance == 0.0 { 0.0 } else { g }
                    }
                );
                Self::console(&mut effects, line.clone().into_bytes(), false);
                if !self.settings.timedemo_log.is_empty() {
                    let path = self.settings.timedemo_log.clone();
                    effects.push(Effect::FileCreate { path: path.clone() });
                    let mut log = format!("# {line}").into_bytes();
                    for d in durations {
                        log.extend_from_slice(format!("{d}\n").as_bytes());
                    }
                    effects.push(Effect::FileAppend {
                        path: path.clone(),
                        bytes: log,
                    });
                    effects.push(Effect::FileClose { path: path.clone() });
                    let mut done = path;
                    done.extend_from_slice(b" written\n");
                    Self::console(&mut effects, done, false);
                }
            }
        }
        self.demo_playing = false;
        self.demo = DemoState::None;
        // CL_DemoCompleted (cl_main.c:877): CL_Disconnect(qtrue),
        // then CL_NextDemo (1188): developer print, clear cvar,
        // add text and execute immediately.
        effects.extend(self.drop_to_menu(true).effects);
        effects.extend(self.next_demo().effects);
        Self::done(effects)
    }
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use alloc::vec;

    fn build(f: impl FnOnce(&mut Writer)) -> Vec<u8> {
        let mut buffer = vec![0u8; MAX_MSGLEN];
        let size = {
            let mut w = Writer {
                data: &mut buffer,
                framing: Framing::Compressed,
                bit: 0,
                size: 0,
                overflowed: false,
            };
            f(&mut w);
            w.size
        };
        buffer.truncate(size);
        buffer
    }
    fn gamestate(pure: bool) -> Vec<u8> {
        gamestate_sys(if pure {
            br"\sv_serverid\77\sv_pure\1\fs_game\baseoa"
        } else {
            br"\sv_serverid\77\sv_pure\0\fs_game\baseoa"
        })
    }
    fn gamestate_sys(systeminfo: &[u8]) -> Vec<u8> {
        build(|w| {
            w.put(0, 32);
            w.put(2, 8);
            w.put(5, 32);
            w.put(3, 8);
            w.put(0, 16);
            w.text(br"\mapname\aggressor\sv_allowDownload\1\sv_dlURL\");
            w.put(3, 8);
            w.put(1, 16);
            w.text(systeminfo);
            w.put(3, 8);
            w.put(2, 16);
            w.text(b"hello");
            let null = [Word::default(); 52];
            let mut base = null;
            base[0] = Word::from_i32(3);
            base[1] = Word::from_i32(7);
            w.put(4, 8);
            entity::write(w, abi::EntityNum::new(3, 1024).unwrap(), &null, &base, true);
            w.put(8, 8);
            w.put(2, 32);
            w.put(1234, 32);
            w.put(8, 8);
        })
    }
    fn snapshot(
        delta: u8,
        time: i32,
        from: &PlayerState,
        to: &PlayerState,
        ents: &[(i32, EntityState, EntityState)],
    ) -> Vec<u8> {
        build(|w| {
            w.put(0, 32);
            w.put(7, 8);
            w.put(time as u32, 32);
            w.put(u32::from(delta), 8);
            w.put(0, 8);
            w.put(2, 8);
            w.put(1, 8);
            w.put(2, 8);
            player::write(w, from, to);
            for (num, base, state) in ents {
                entity::write(
                    w,
                    abi::EntityNum::new(*num, 1024).unwrap(),
                    base,
                    state,
                    true,
                );
            }
            w.put(1023, 10);
            w.put(8, 8);
        })
    }
    fn ent(num: i32, etype: i32) -> EntityState {
        let mut e = [Word::default(); 52];
        e[0] = Word::from_i32(num);
        e[1] = Word::from_i32(etype);
        e
    }
    fn valid_paks() -> PakFacts {
        let mut paks = PakFacts {
            referenced_names: vec![b"baseoa/pak0".to_vec()],
            referenced_checksums: b"111 ".to_vec(),
            base_dir: b"baseq3".to_vec(),
            base_paks: 9,
            mission_dir: Some(b"missionpack".to_vec()),
            mission_paks: 4,
            cgame_pure_checksum: Some(111),
            ui_pure_checksum: Some(222),
            general_pure_checksums: vec![111, 222],
            checksum_feed: 1234,
            server_id: 77,
            ..PakFacts::default()
        };
        paks.referenced_pure_report = ClientCore::expected_pure_report(&paks).unwrap();
        paks
    }
    fn errors(e: &Effects) -> Vec<Vec<u8>> {
        e.effects
            .iter()
            .filter_map(|x| match x {
                Effect::Error { code: 1, reason } => Some(reason.clone()),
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
    fn gamestate_snapshot_delta_and_invalid_delta() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server_message_sequence = 1;
        let e = core.parse_server_message(&gamestate(false), &valid_paks());
        assert!(errors(&e).is_empty(), "{:?}", errors(&e));
        assert_eq!(core.settings.fs_game, b"baseoa");
        assert_eq!(core.state, SessionState::Loading);
        assert_eq!(core.client_num, 2);
        assert_eq!(core.checksum_feed, 1234);
        assert_eq!(core.server_id, 77);
        assert_eq!(core.mapname, b"aggressor");
        assert_eq!(core.configstrings[2], b"hello");
        // Host mirror invalidation rides this counter; a gamestate
        // that writes configstrings must bump it.
        assert!(core.configstrings_generation > 0);
        assert_eq!(core.entity_baselines[3][1].as_i32(), 7);
        assert!(
            e.effects
                .iter()
                .any(|x| matches!(x, Effect::LoadLevel { .. }))
        );
        // Uncompressed snapshot with server command bound to it.
        let null_ps = [Word::default(); 117];
        let mut ps = null_ps;
        ps[0] = Word::from_i32(9000);
        let mut msg = build(|w| {
            w.put(0, 32);
            w.put(5, 8);
            w.put(6, 32);
            w.text(b"print \"hi\"");
            w.put(5, 8);
            w.put(6, 32);
            w.text(b"print \"dup\"");
        });
        // Append snapshot body by reparsing a combined stream:
        let snap = snapshot(
            0,
            10000,
            &null_ps,
            &ps,
            &[(3, ent(3, 7), ent(3, 8)), (5, ent(5, 0), ent(5, 9))],
        );
        msg.truncate(msg.len());
        core.server_message_sequence = 2;
        core.parse_server_message(&msg, &PakFacts::default());
        assert_eq!(core.server_command_sequence, 6);
        assert_eq!(core.server_commands[6], b"print \"hi\"");
        let snap_gen_before = core.snap_generation;
        let e = core.parse_server_message(&snap, &PakFacts::default());
        assert!(errors(&e).is_empty());
        assert!(core.snap.summary.valid);
        assert!(core.snap_generation > snap_gen_before);
        assert_eq!(core.snap.areamask[..2], [1, 2]);
        assert_eq!(core.snap.entities.len(), 2);
        assert_eq!(core.snap.entities[0][1].as_i32(), 8);
        assert_eq!(core.snap.server_command_num, 6);
        assert!(core.new_snapshots);
        // Delta snapshot: ent3 changes, ent5 copied unchanged.
        let mut ps2 = ps;
        ps2[0] = Word::from_i32(10000);
        core.server_message_sequence = 3;
        let snap2 = snapshot(1, 11000, &ps, &ps2, &[(3, ent(3, 8), ent(3, 10))]);
        core.parse_server_message(&snap2, &PakFacts::default());
        assert_eq!(core.snap.entities.len(), 2);
        assert_eq!(core.snap.entities[0][1].as_i32(), 10);
        assert_eq!(core.snap.entities[1][0].as_i32(), 5);
        // Removal of ent5, ent3 unchanged via trailing copy.
        core.server_message_sequence = 4;
        let snap3 = build(|w| {
            w.put(0, 32);
            w.put(7, 8);
            w.put(12000, 32);
            w.put(1, 8);
            w.put(0, 8);
            w.put(0, 8);
            player::write(w, &ps2, &ps2);
            entity::send_removal(w, 5);
            w.put(1023, 10);
            w.put(8, 8);
        });
        core.parse_server_message(&snap3, &PakFacts::default());
        assert_eq!(core.snap.entities.len(), 1);
        assert_eq!(core.snap.entities[0][0].as_i32(), 3);
        // Invalid delta: discarded, wording, snap unchanged.
        let snap_gen_valid = core.snap_generation;
        core.server_message_sequence = 40;
        let bad = snapshot(5, 13000, &ps2, &ps2, &[]);
        let e = core.parse_server_message(&bad, &PakFacts::default());
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Delta frame too old.\n" || l.starts_with(b"Delta from invalid"))
        );
        assert_eq!(core.snap.summary.message_num, 4);
        assert_eq!(core.snap_generation, snap_gen_valid);
        // get_snapshot bounds.
        assert!(core.get_snapshot(4).0.is_some());
        assert!(core.get_snapshot(99).0.is_none());
    }

    #[test]
    fn voip_opus_packet_becomes_voice_effect() {
        // E4.5: svc_voipOpus replaces the wire skip.
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        let msg = build(|w| {
            w.put(0, 32);
            w.put(10, 8);
            w.put(3, 16);
            w.put(2, 8);
            w.put(9, 32);
            w.put(1, 8);
            w.put(3, 16);
            w.put(3, 2);
            for b in [0xaa_u32, 0xbb, 0xcc] {
                w.put(b, 8);
            }
            w.put(8, 8);
        });
        let e = core.parse_server_message(&msg, &PakFacts::default());
        assert!(errors(&e).is_empty());
        assert!(e.effects.iter().any(|x| matches!(x,
            Effect::Voice { sender: 3, generation: 2, sequence: 9, frames: 1, flags: 3, data }
            if data == &alloc::vec![0xaa, 0xbb, 0xcc])));
    }

    #[test]
    fn malformed_messages_match_c_errors() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        let e = core.parse_server_message(
            &build(|w| {
                w.put(0, 32);
                w.put(42, 8);
            }),
            &PakFacts::default(),
        );
        assert_eq!(
            errors(&e),
            vec![b"CL_ParseServerMessage: Illegible server message".to_vec()]
        );
        let e = core.parse_server_message(
            &build(|w| {
                w.put(0, 32);
                w.put(2, 8);
                w.put(0, 32);
                w.put(3, 8);
                w.put(1024, 16);
                w.text(b"x");
            }),
            &PakFacts::default(),
        );
        assert_eq!(
            errors(&e),
            vec![b"configstring > MAX_CONFIGSTRINGS".to_vec()]
        );
        let e = core.parse_server_message(
            &build(|w| {
                w.put(0, 32);
                w.put(2, 8);
                w.put(0, 32);
                w.put(1, 8);
            }),
            &PakFacts::default(),
        );
        assert_eq!(
            errors(&e),
            vec![b"CL_ParseGamestate: bad command byte".to_vec()]
        );
        core.server_message_sequence = 1;
        let e = core.parse_server_message(
            &build(|w| {
                w.put(0, 32);
                w.put(7, 8);
                w.put(1000, 32);
                w.put(0, 8);
                w.put(0, 8);
                w.put(33, 8);
            }),
            &PakFacts::default(),
        );
        assert_eq!(
            errors(&e),
            vec![b"CL_ParseSnapshot: Invalid size 33 for areamask".to_vec()]
        );
    }

    #[test]
    fn server_command_intercepts_bcs_cs_disconnect() {
        let mut core = ClientCore::default();
        core.state = SessionState::Active;
        core.configstrings = vec![Vec::new(); MAX_CONFIGSTRINGS];
        core.server_commands = vec![Vec::new(); 64];
        core.server_command_sequence = 10;
        core.server_commands[7] = b"bcs0 2 \"hel".to_vec();
        core.server_commands[8] = b"bcs1 2 lo".to_vec();
        core.server_commands[9] = b"bcs2 2 world".to_vec();
        assert!(core.get_server_command(7).0.is_none());
        assert!(core.get_server_command(8).0.is_none());
        let (cmd, _) = core.get_server_command(9);
        assert!(cmd.is_some());
        assert_eq!(core.configstrings[2], b"helloworld");
        core.server_commands[10] = b"disconnect \"kicked\"".to_vec();
        let (cmd, e) = core.get_server_command(10);
        assert!(cmd.is_none());
        assert_eq!(errors(&e), vec![b"Server disconnected - kicked".to_vec()]);
        let (_, e) = core.get_server_command(11);
        assert_eq!(
            errors(&e),
            vec![b"CL_GetServerCommand: requested a command not received".to_vec()]
        );
    }

    #[test]
    fn download_flow_and_malformed_cases() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server = Some(EndpointId(1));
        let paks = PakFacts {
            download_list: b"@baseoa/pak9.pk3@baseoa/pak9.pk3".to_vec(),
            ..valid_paks()
        };
        let e = core.parse_server_message(&gamestate(false), &paks);
        assert!(consoles(&e).iter().any(|l| l.starts_with(b"Need paks: ")));
        assert_eq!(core.state, SessionState::Connected);
        assert!(
            core.reliable_out
                .iter()
                .any(|(_, t)| t == b"download baseoa/pak9.pk3")
        );
        let chunk = build(|w| {
            w.put(0, 32);
            w.put(6, 8);
            w.put(0, 16);
            w.put(5, 32);
            w.put(5, 16);
            for b in b"hello" {
                w.put(u32::from(*b), 8);
            }
            w.put(8, 8);
        });
        let e = core.parse_server_message(&chunk, &paks);
        assert!(
            e.effects
                .iter()
                .any(|x| matches!(x, Effect::FileAppend { bytes, .. } if bytes == b"hello"))
        );
        assert!(core.reliable_out.iter().any(|(_, t)| t == b"nextdl 0"));
        // Wrong block: consumed, developer wording, no nextdl 1 yet.
        let wrong = build(|w| {
            w.put(0, 32);
            w.put(6, 8);
            w.put(7, 16);
            w.put(1, 16);
            w.put(b'x' as u32, 8);
            w.put(8, 8);
        });
        let e = core.parse_server_message(&wrong, &paks);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"CL_ParseDownload: Expected block 1, got 7\n")
        );
        let eof = build(|w| {
            w.put(0, 32);
            w.put(6, 8);
            w.put(1, 16);
            w.put(0, 16);
            w.put(8, 8);
        });
        let e = core.parse_server_message(&eof, &paks);
        assert!(
            e.effects
                .iter()
                .any(|x| matches!(x, Effect::FileRename { .. }))
        );
        assert!(core.reliable_out.iter().any(|(_, t)| t == b"donedl"));
        // Unsolicited download.
        let mut core2 = ClientCore::default();
        core2.state = SessionState::Connected;
        let e = core2.parse_server_message(&chunk, &PakFacts::default());
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l.starts_with(b"Server sending download"))
        );
        // Negative size refusal wording is the error.
        let mut core3 = ClientCore::default();
        core3.state = SessionState::Connected;
        core3.download_temp_name = b"x.tmp".to_vec();
        core3.download_name = b"x".to_vec();
        let refuse = build(|w| {
            w.put(0, 32);
            w.put(6, 8);
            w.put(0, 16);
            w.put((-1i32) as u32, 32);
            w.text(b"File not found");
            w.put(8, 8);
        });
        let e = core3.parse_server_message(&refuse, &PakFacts::default());
        assert_eq!(errors(&e), vec![b"File not found".to_vec()]);
    }

    #[test]
    fn demo_record_playback_roundtrip_and_timedemo() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server_message_sequence = 1;
        core.parse_server_message(&gamestate(false), &valid_paks());
        core.state = SessionState::Active;
        let e = core.start_record(Some(b"test1"), &PakFacts::default());
        let recorded: Vec<u8> = e
            .effects
            .iter()
            .filter_map(|x| match x {
                Effect::FileAppend { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .concat();
        assert!(!recorded.is_empty());
        // Playback into a fresh core reproduces gamestate.
        let mut play = ClientCore::default();
        play.start_demo_playback(b"test1.dm_71", true, 71);
        let e = play.feed_demo(&recorded, false, 1000, &valid_paks());
        assert!(errors(&e).is_empty(), "{:?}", errors(&e));
        assert_eq!(play.configstrings[2], b"hello");
        assert_eq!(play.client_num, 2);
        // Truncated + oversize.
        let mut play2 = ClientCore::default();
        play2.start_demo_playback(b"x.dm_71", true, 71);
        let mut trunc = Vec::new();
        trunc.extend_from_slice(&1i32.to_le_bytes());
        trunc.extend_from_slice(&100i32.to_le_bytes());
        trunc.extend_from_slice(b"short");
        let e = play2.feed_demo(&trunc, true, 0, &PakFacts::default());
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Demo file was truncated.\n")
        );
        let mut play3 = ClientCore::default();
        play3.start_demo_playback(b"x.dm_71", true, 71);
        let mut big = Vec::new();
        big.extend_from_slice(&1i32.to_le_bytes());
        big.extend_from_slice(&99999i32.to_le_bytes());
        let e = play3.feed_demo(&big, false, 0, &PakFacts::default());
        assert_eq!(
            errors(&e),
            vec![b"CL_ReadDemoMessage: demoMsglen > MAX_MSGLEN".to_vec()]
        );
        // Timedemo accounting + summary.
        let mut td = ClientCore::default();
        td.settings.timedemo = true;
        td.start_demo_playback(b"x.dm_71", true, 71);
        td.timedemo_frame(1000);
        td.timedemo_frame(1010);
        td.timedemo_frame(1030);
        assert_eq!(td.timedemo.frames, 3);
        let e = td.demo_completed(1100);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l.starts_with(b"3 frames 0.1 seconds")),
            "{:?}",
            consoles(&e)
        );
    }

    #[test]
    fn demo_playback_unsupported_protocol_line_and_host_walk() {
        // Host walk (CL_WalkDemoExt) opened a retry file at the
        // current protocol; the domain still prints the
        // unsupported-extension line (cl_main.c:1119) and records
        // playback for the opened file.
        let mut core = ClientCore::default();
        let e = core.start_demo_playback(b"match.dm_99", true, 71);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Protocol 99 not supported for demos\n"),
            "{:?}",
            consoles(&e)
        );
        assert!(core.demo_playing);
        assert_eq!(core.state, SessionState::Connected);
        // Supported extensions (current 71, demo_protocols 67/66)
        // print no such line.
        for arg in [&b"match.dm_71"[..], b"match.dm_67", b"match.dm_66"] {
            let mut core = ClientCore::default();
            let e = core.start_demo_playback(arg, true, 71);
            assert!(
                !consoles(&e).iter().any(|l| l.starts_with(b"Protocol ")),
                "{arg:?}: {:?}",
                consoles(&e)
            );
        }
        // Walk found nothing: line first, then the couldn't-open
        // error, and no playback state.
        let mut core = ClientCore::default();
        let e = core.start_demo_playback(b"match.dm_99", false, -1);
        assert!(
            consoles(&e)
                .iter()
                .any(|l| l == b"Protocol 99 not supported for demos\n")
        );
        assert_eq!(
            errors(&e),
            vec![b"couldn't open demos/match.dm_99".to_vec()]
        );
        assert!(!core.demo_playing);
    }

    #[test]
    fn downloads_complete_flushes_memory_before_load_level() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server = Some(EndpointId(1));
        let e = core.parse_server_message(&gamestate(false), &valid_paks());
        let flush = e.effects.iter().position(|x| {
            matches!(
                x,
                Effect::Lifecycle {
                    call: crate::LifecycleCall::FlushMemory
                }
            )
        });
        let load = e
            .effects
            .iter()
            .position(|x| matches!(x, Effect::LoadLevel { .. }));
        assert!(
            flush.is_some() && load.is_some() && flush < load,
            "{:?}",
            e.effects
        );
    }

    #[test]
    fn pure_gamestate_queues_cp() {
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server = Some(EndpointId(1));
        let mut paks = PakFacts {
            referenced_names: vec![b"baseoa/pak0".to_vec()],
            referenced_checksums: b"111 ".to_vec(),
            base_dir: b"baseq3".to_vec(),
            base_paks: 9,
            mission_dir: Some(b"missionpack".to_vec()),
            mission_paks: 4,
            cgame_pure_checksum: Some(111),
            ui_pure_checksum: Some(222),
            general_pure_checksums: vec![111, 222],
            checksum_feed: 1234,
            server_id: 77,
            ..PakFacts::default()
        };
        paks.referenced_pure_report = ClientCore::expected_pure_report(&paks).unwrap();
        core.parse_server_message(&gamestate(true), &paks);
        core.send_pure_checksums(&paks);
        assert!(core.pure_server);
        assert!(
            core.reliable_out
                .iter()
                .any(|(_, t)| t.starts_with(b"cp 77 ")),
            "{:?}",
            core.reliable_out
        );
    }

    #[test]
    fn fs_game_set_invalid_and_absent() {
        // Dotted name is valid in C (FS_InvalidGameDir rejects only
        // ".", "..", '/', '\\').
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.settings.fs_game = b"oldgame".to_vec();
        let e = core.parse_server_message(
            &gamestate_sys(br"\sv_serverid\77\sv_pure\0\fs_game\baseoa.v2"),
            &valid_paks(),
        );
        assert!(errors(&e).is_empty(), "{:?}", errors(&e));
        assert_eq!(core.settings.fs_game, b"baseoa.v2");
        // Invalid value: warning wording, fs_game cleared (gameSet
        // stays false, cl_parse.c:431-434).
        for bad in [
            &br"\sv_serverid\77\fs_game\.."[..],
            br"\sv_serverid\77\fs_game\a/b",
        ] {
            let mut core = ClientCore::default();
            core.state = SessionState::Connected;
            core.settings.fs_game = b"oldgame".to_vec();
            let e = core.parse_server_message(&gamestate_sys(bad), &valid_paks());
            // Retained CL_SystemInfoChanged leg prints the C
            // warning once; domain emits the ordered leg instead
            // of a duplicate console line.
            assert!(e.effects.iter().any(|x| matches!(
                x,
                Effect::Lifecycle {
                    call: LifecycleCall::SystemInfo { .. }
                }
            )));
            assert!(
                !consoles(&e)
                    .iter()
                    .any(|l| l.starts_with(b"^3WARNING: Server sent invalid fs_game value "))
            );
            assert!(core.settings.fs_game.is_empty());
        }
        // Absent fs_game clears a previously set value.
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.settings.fs_game = b"oldgame".to_vec();
        core.parse_server_message(&gamestate_sys(br"\sv_serverid\77\sv_pure\0"), &valid_paks());
        assert!(core.settings.fs_game.is_empty());
    }

    #[test]
    fn non_pure_gamestate_still_queues_cp() {
        // CL_DownloadsComplete calls CL_SendPureChecksums
        // unconditionally (cl_main.c:2161); sv_pure 0 still queues cp.
        let mut core = ClientCore::default();
        core.state = SessionState::Connected;
        core.server = Some(EndpointId(1));
        let e = core.parse_server_message(&gamestate(false), &valid_paks());
        core.send_pure_checksums(&valid_paks());
        assert!(errors(&e).is_empty(), "{:?}", errors(&e));
        assert!(!core.pure_server);
        assert!(
            core.reliable_out
                .iter()
                .any(|(_, t)| t.starts_with(b"cp 77 ")),
            "{:?}",
            core.reliable_out
        );
    }
}
