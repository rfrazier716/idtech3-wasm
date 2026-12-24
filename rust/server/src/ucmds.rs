//! The engine's own client commands (M3.5 scaffold): the
//! `ucmds` table beyond `userinfo` and `disconnect`
//! (sv_client.c:1934) — `cp` purity, `vdr`, the download
//! commands, and `voip` — plus download writing
//! (`SV_WriteDownloadToClient`, sv_client.c:1094).
//!
//! Filled by M3.5 against the scaffold signatures. The
//! domain judges and settles state; effects are
//! values the host performs in C's order, as in M3.2-M3.4.
//! Console and reply lines are byte-exact, developer flag
//! included. Every transmit goes through the M3.4 wrapper:
//! this module composes message bytes, the host sends them
//! with `transmit_message`, never around it.
//!
//! Ownership, decided here:
//!
//! - Seat state lives on the seat: [`SeatDownload`](crate::server::SeatDownload),
//!   [`SeatPurity`](crate::server::SeatPurity),
//!   [`SeatVoice`](crate::server::SeatVoice) (server.rs). The download
//!   file itself stays behind the host's `Engine` services;
//!   the domain holds only the opaque handle value and reads
//!   through a closure the host supplies, as the lobby draws
//!   randomness through one (M2 E1).
//! - Judgment stays in the decision modules: `purity::judge`
//!   for `cp`, `download::judge` / `download::words` for a
//!   download request. This module owns sequencing and state,
//!   never the rules.
//! - `voip` is a live command, not reported-only: the web
//!   build defines `USE_VOIP` (see [`SeatVoice`](crate::server::SeatVoice)). The voice
//!   packet path (`SV_UserVoip`) is the M3.4 amendment that
//!   rides with this slice; its queue lives on the seat too.

use alloc::vec::Vec;

use crate::download::{self, Denial, Policy};
use crate::lobby::Line;
use crate::purity::{self, Expectation, Purity};
use crate::server::{DOWNLOAD_BLOCK_SIZE, DOWNLOAD_PATH_LIMIT, SeatEffect, SeatState, Server};
use crate::settings;
use crate::wire::{Outgoing, svc};

fn console(developer: bool, text: Vec<u8>) -> SeatEffect {
    SeatEffect::Console(Line { developer, text })
}

fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut text = Vec::new();
    for part in parts {
        text.extend_from_slice(part);
    }
    text
}

fn itoa(value: i32) -> Vec<u8> {
    alloc::format!("{value}").into_bytes()
}

/// How one client command settled in the domain. The host
/// performs `effects` in order, then acts on the arm: a drop
/// is a full `drop_client` with `reason`, byte-exact; a
/// gamestate resend is `send_client_gamestate` (`donedl`,
/// sv_client.c:1035).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UcmdStep {
    Done {
        effects: Vec<SeatEffect>,
    },
    Drop {
        reason: Vec<u8>,
        effects: Vec<SeatEffect>,
    },
    ResendGamestate {
        effects: Vec<SeatEffect>,
    },
}

/// How far opening a seat's download got
/// (`SV_WriteDownloadToClient`'s first-call half,
/// sv_client.c:1106). The host drives the two steps around
/// its `Engine::fs_open_read` service, as intake drives the
/// game consultations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadOpen {
    /// No download wanted (`!*cl->downloadName`), or the file
    /// is already open: write blocks with
    /// [`Server::write_download_block`].
    Ready,
    /// The request may be served; open `name` through the
    /// engine, then [`Server::settle_download_open`]. The
    /// name is the seat's, cut as C cuts it.
    Open { name: Vec<u8> },
    /// Refused before opening: perform `effects` (the console
    /// line), then transmit `message` through the wrapper.
    /// The message is the whole download message C composes:
    /// the `lastClientCommand` long, `svc_download`, block 0,
    /// size -1, the refusal text, `svc_EOF`
    /// (sv_client.c:1198, :1470). The seat's download name is
    /// already cleared, as C clears it.
    Refused {
        effects: Vec<SeatEffect>,
        message: Vec<u8>,
    },
}

/// One download write (`SV_WriteDownloadToClient`'s pumping
/// half, sv_client.c:1219, composed as
/// `SV_SendDownloadMessages` composes it, sv_client.c:1462).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadWrite {
    /// Nothing to transmit: no download, the window is fully
    /// unacknowledged and the retransmit second has not
    /// passed, or every block is acknowledged
    /// (sv_client.c:1252, :1262). `effects` carries any
    /// developer lines the reads produced (none in C today;
    /// kept so the shape matches the other steps).
    Idle { effects: Vec<SeatEffect> },
    /// Transmit `message` through the M3.4 wrapper. The
    /// message is the `lastClientCommand` long, `svc_download`,
    /// the block number, the file size on block 0 only, the
    /// block size, the block bytes, and `svc_EOF`
    /// (sv_client.c:1270). `effects` carries the
    /// `writing block` developer line, in C's order before
    /// the send settles.
    Block {
        effects: Vec<SeatEffect>,
        message: Vec<u8>,
    },
}

impl Server {
    /// Judges a `cp` report (`SV_VerifyPaks_f`,
    /// sv_client.c:1678 product arm over `purity::judge`).
    /// `words` are the command's words after the name;
    /// `expected` is built by the host from the intake facts
    /// and the engine's checksums service. Not pure
    /// (`sv_pure` 0) is the host's early return, as C's is;
    /// this is only called when pure. A stale report prints
    /// the `ignoring outdated cp command from client %s`
    /// developer line and changes nothing. An authentic one
    /// settles `got_cp` and `authentic` 1. An unpure one
    /// settles `got_cp`, `authentic` 0, the seat active with
    /// its snapshot clock cleared, and returns the snapshot
    /// effect before the drop, in C's order
    /// (sv_client.c:1701), with C's reason byte-exact:
    /// `Unpure Client. You may need to enable in-game
    /// downloads to connect to this server (set
    /// cl_allowDownload 1)`.
    pub fn verify_paks(
        &mut self,
        seat: usize,
        words: &[&[u8]],
        expected: &Expectation<'_>,
    ) -> UcmdStep {
        match purity::judge(words, expected) {
            Purity::Stale => {
                let name = self.seats()[seat].name.clone();
                UcmdStep::Done {
                    effects: alloc::vec![console(
                        true,
                        joined(&[b"ignoring outdated cp command from client ", &name, b"\n",]),
                    )],
                }
            }
            Purity::Authentic => {
                let slot = &mut self.seats_mut()[seat];
                slot.purity.got_cp = true;
                slot.purity.authentic = 1;
                UcmdStep::Done {
                    effects: Vec::new(),
                }
            }
            Purity::Unpure => {
                let slot = &mut self.seats_mut()[seat];
                slot.purity.got_cp = true;
                slot.purity.authentic = 0;
                slot.timing.last_snapshot_at = 0;
                slot.state = SeatState::Active;
                UcmdStep::Drop {
                    reason: b"Unpure Client. You may need to enable in-game downloads \
                             to connect to this server (set cl_allowDownload 1)"
                        .to_vec(),
                    effects: alloc::vec![SeatEffect::SnapshotNow { seat }],
                }
            }
        }
    }

    /// Resets the purity verdict (`SV_ResetPureClient_f`,
    /// the `vdr` command, sv_client.c:1719): `authentic` 0,
    /// `got_cp` false, no lines.
    pub fn reset_purity(&mut self, seat: usize) -> UcmdStep {
        let slot = &mut self.seats_mut()[seat];
        slot.purity.authentic = 0;
        slot.purity.got_cp = false;
        UcmdStep::Done {
            effects: Vec::new(),
        }
    }

    /// Begins a download (`SV_BeginDownload_f`,
    /// sv_client.c:1075): any running download closes first
    /// (its handle rides the effect), then the name is kept,
    /// cut to [`crate::server::DOWNLOAD_PATH_LIMIT`] - 1 as
    /// `Q_strncpyz` cuts it. Nothing opens yet: the first
    /// write judges and opens. An empty name is kept empty,
    /// which is no download, as C leaves it.
    pub fn begin_download(&mut self, seat: usize, name: &[u8]) -> UcmdStep {
        let close = self.close_download(seat);
        let keep = name.len().min(DOWNLOAD_PATH_LIMIT - 1);
        self.seats_mut()[seat].download.name = name[..keep].to_vec();
        UcmdStep::Done {
            effects: alloc::vec![close],
        }
    }

    /// `SV_CloseDownload` (sv_client.c:988): the name and the
    /// handle go, the buffered bytes go, the block sizes and
    /// counters keep their stale values, as C leaves them.
    /// The handle rides the effect for the host to close.
    fn close_download(&mut self, seat: usize) -> SeatEffect {
        let download = &mut self.seats_mut()[seat].download;
        let handle = download.handle.take();
        download.name.clear();
        for block in &mut download.blocks {
            block.data.clear();
        }
        SeatEffect::CloseDownload { seat, handle }
    }

    /// Acknowledges a download block (`SV_NextDownload_f`,
    /// sv_client.c:1046). `block` is `atoi` of the argument,
    /// read by the host as C reads it. The expected block
    /// prints the `client acknowledge of block %d` developer
    /// line; a zero-size block there completes the download
    /// (`file "%s" completed`, then close, handle on the
    /// effect); otherwise the send clock stamps `now` and
    /// the client block advances. Any other block drops the
    /// seat with `broken download`, byte-exact.
    pub fn next_download(&mut self, seat: usize, block: i32, now: i32) -> UcmdStep {
        if block != self.seats()[seat].download.client_block {
            return UcmdStep::Drop {
                reason: b"broken download".to_vec(),
                effects: Vec::new(),
            };
        }
        let mut effects = alloc::vec![console(
            true,
            joined(&[
                b"clientDownload: ",
                itoa(seat as i32).as_slice(),
                b" : client acknowledge of block ",
                itoa(block).as_slice(),
                b"\n",
            ]),
        )];
        let download = &self.seats()[seat].download;
        let index = download
            .client_block
            .rem_euclid(download.blocks.len() as i32) as usize;
        if download.blocks[index].size == 0 {
            let name = download.name.clone();
            effects.push(console(
                false,
                joined(&[
                    b"clientDownload: ",
                    itoa(seat as i32).as_slice(),
                    b" : file \"",
                    &name,
                    b"\" completed\n",
                ]),
            ));
            effects.push(self.close_download(seat));
            return UcmdStep::Done { effects };
        }
        let download = &mut self.seats_mut()[seat].download;
        download.send_time = now;
        download.client_block = download.client_block.wrapping_add(1);
        UcmdStep::Done { effects }
    }

    /// Aborts a download (`SV_StopDownload_f`,
    /// sv_client.c:1015): a running download prints the
    /// `file "%s" aborted` developer line, then closes
    /// (handle on the effect). No download, no line.
    pub fn stop_download(&mut self, seat: usize) -> UcmdStep {
        let mut effects = Vec::new();
        let name = self.seats()[seat].download.name.clone();
        if !name.is_empty() {
            effects.push(console(
                true,
                joined(&[
                    b"clientDownload: ",
                    itoa(seat as i32).as_slice(),
                    b" : file \"",
                    &name,
                    b"\" aborted\n",
                ]),
            ));
        }
        effects.push(self.close_download(seat));
        UcmdStep::Done { effects }
    }

    /// Downloads finished (`SV_DoneDownload_f`,
    /// sv_client.c:1029): an active seat is ignored whole;
    /// otherwise the `clientDownload: %s Done` developer line
    /// (the seat's name) and a gamestate resend.
    pub fn done_download(&mut self, seat: usize) -> UcmdStep {
        if self.seats()[seat].state == SeatState::Active {
            return UcmdStep::Done {
                effects: Vec::new(),
            };
        }
        let name = self.seats()[seat].name.clone();
        UcmdStep::ResendGamestate {
            effects: alloc::vec![console(
                true,
                joined(&[b"clientDownload: ", &name, b" Done\n"]),
            )],
        }
    }

    /// A `voip` command (`SV_Voip_f`, sv_client.c:1914):
    /// `argv` is the whole command, name first. `ignore` and
    /// `unignore` take a seat number as C reads it (leading
    /// digit, then `atoi`, in range); `muteall` and
    /// `unmuteall` set the mute. Anything else, including a
    /// missing argument, changes nothing. No lines.
    pub fn voice_command(&mut self, seat: usize, argv: &[Vec<u8>]) -> UcmdStep {
        match argv.get(1).map(Vec::as_slice) {
            Some(b"ignore") => self.update_voice_ignore(seat, argv.get(2), true),
            Some(b"unignore") => self.update_voice_ignore(seat, argv.get(2), false),
            Some(b"muteall") => self.seats_mut()[seat].voice.muted_all = true,
            Some(b"unmuteall") => self.seats_mut()[seat].voice.muted_all = false,
            _ => {}
        }
        UcmdStep::Done {
            effects: Vec::new(),
        }
    }

    /// `SV_UpdateVoipIgnore` (sv_client.c:1899): a leading
    /// digit, then `atoi`, in range, or nothing changes.
    fn update_voice_ignore(&mut self, seat: usize, id: Option<&Vec<u8>>, ignore: bool) {
        let Some(id) = id else { return };
        if !id.first().is_some_and(u8::is_ascii_digit) {
            return;
        }
        let id = settings::number(id);
        if let Ok(id) = usize::try_from(id)
            && id < self.seats()[seat].voice.ignore.len()
        {
            self.seats_mut()[seat].voice.ignore[id] = ignore;
        }
    }

    /// Judges whether the seat's download may open
    /// (`SV_WriteDownloadToClient`, sv_client.c:1306, over
    /// `download::judge`). `policy` is built by the host from
    /// the intake facts and the engine's checksums service.
    /// A refusal composes its message here (the words are
    /// `download::words`, the console line prefixed
    /// `clientDownload: %d : ` with the seat number) and
    /// clears the name; the file is never opened for a
    /// refused request, as C opens only when judged servable.
    pub fn download_open_step(&mut self, seat: usize, policy: &Policy<'_>) -> DownloadOpen {
        let download = &self.seats()[seat].download;
        if download.name.is_empty() || download.handle.is_some() {
            return DownloadOpen::Ready;
        }
        match download::judge(&download.name, policy) {
            Ok(()) => DownloadOpen::Open {
                name: download.name.clone(),
            },
            Err(denial) => self.refuse_download(seat, denial, policy.pure),
        }
    }

    /// A refusal, composed whole: the console line, then the
    /// block-zero message, and the name cleared, as C leaves
    /// it (sv_client.c:1198 product arm). The message carries
    /// the `lastClientCommand` long and `svc_EOF` the host's
    /// `SV_SendDownloadMessages` composition adds.
    fn refuse_download(&mut self, seat: usize, denial: Denial, pure: bool) -> DownloadOpen {
        let name = self.seats()[seat].download.name.clone();
        let (line, text) = download::words(denial, &name, pure);
        let mut effects = alloc::vec![console(
            false,
            joined(&[
                b"clientDownload: ",
                itoa(seat as i32).as_slice(),
                b" : ",
                &line,
            ]),
        )];
        let mut out = Outgoing::new();
        out.long(self.seats()[seat].reliable.last_client_command);
        out.byte(svc::DOWNLOAD);
        out.short(0);
        out.long(-1);
        if let Some(line) = out.text(&text) {
            effects.push(SeatEffect::Console(line));
        }
        out.byte(svc::EOF);
        // The wrapper's own EOF, through the bitstream.
        out.byte(svc::EOF);
        self.seats_mut()[seat].download.name.clear();
        DownloadOpen::Refused {
            effects,
            message: out.bytes().to_vec(),
        }
    }

    /// Settles the host's open attempt: `opened` is the
    /// engine's handle and file length, `None` when the file
    /// is absent, which is the `Missing` refusal
    /// (sv_client.c:1321) composed as in
    /// [`Server::download_open_step`], with `pure` wording
    /// the refusal. Success prints `clientDownload: %d :
    /// beginning "%s"`, keeps the handle and size, and zeroes
    /// the block counters, count, and EOF flag
    /// (sv_client.c:1342); block sizes and the send clock
    /// keep their stale values, as C leaves them.
    pub fn settle_download_open(
        &mut self,
        seat: usize,
        opened: Option<(u32, i32)>,
        pure: bool,
    ) -> DownloadOpen {
        let Some((handle, size)) = opened else {
            return self.refuse_download(seat, Denial::Missing, pure);
        };
        let download = &mut self.seats_mut()[seat].download;
        download.handle = Some(handle);
        download.size = size;
        download.current_block = 0;
        download.client_block = 0;
        download.xmit_block = 0;
        download.count = 0;
        download.eof = false;
        // The `beginning` line is the host's to print: Ready
        // carries no effects, and the host knows the seat and
        // the name it just opened (see send_download_message).
        DownloadOpen::Ready
    }

    /// Writes the next download block
    /// (`SV_WriteDownloadToClient`, sv_client.c:1352): reads
    /// ahead while the window has room and bytes remain,
    /// through `read` (the host's `Engine::fs_read` over the
    /// seat's handle; the count it returns is C's `FS_Read`
    /// count, negative only from a failing filesystem, which
    /// ends the read-ahead with the count forced to the size,
    /// sv_client.c:1373), buffers the EOF block when the file
    /// is fully read and the window has room, retransmits
    /// from the client block when the whole window went
    /// unacknowledged for over a second, and composes one
    /// block message. `now` is server time. The send clock
    /// stamps `now` on every block written.
    pub fn write_download_block(
        &mut self,
        seat: usize,
        now: i32,
        read: &mut impl FnMut(u32, &mut [u8]) -> i32,
    ) -> DownloadWrite {
        let idle = DownloadWrite::Idle {
            effects: Vec::new(),
        };
        let Some(handle) = self.seats()[seat].download.handle else {
            return idle;
        };
        if self.seats()[seat].download.name.is_empty() {
            return idle;
        }
        // Read ahead while the window has room and bytes
        // remain (sv_client.c:1352 product arm).
        loop {
            let download = &self.seats()[seat].download;
            let window = download.blocks.len() as i32;
            if download.current_block.wrapping_sub(download.client_block) >= window
                || download.size == download.count
            {
                break;
            }
            let index = download.current_block.rem_euclid(window) as usize;
            let mut buffer = alloc::vec![0u8; DOWNLOAD_BLOCK_SIZE];
            let read_count = read(handle, &mut buffer);
            let download = &mut self.seats_mut()[seat].download;
            download.blocks[index].size = read_count;
            if read_count < 0 {
                // EOF right now: the count is forced to the
                // size and the block is not counted
                // (sv_client.c:1373); the EOF block below
                // overwrites the negative size with 0 at
                // this index, as C does.
                download.blocks[index].data.clear();
                download.count = download.size;
                break;
            }
            let kept = (read_count as usize).min(DOWNLOAD_BLOCK_SIZE);
            buffer.truncate(kept);
            download.blocks[index].data = buffer;
            download.count = download.count.wrapping_add(read_count);
            download.current_block = download.current_block.wrapping_add(1);
        }
        // The EOF block, when the file is fully read and the
        // window has room.
        {
            let download = &mut self.seats_mut()[seat].download;
            let window = download.blocks.len() as i32;
            if download.count == download.size
                && !download.eof
                && download.current_block.wrapping_sub(download.client_block) < window
            {
                let index = download.current_block.rem_euclid(window) as usize;
                download.blocks[index].size = 0;
                download.current_block = download.current_block.wrapping_add(1);
                download.eof = true;
            }
        }
        let download = &mut self.seats_mut()[seat].download;
        if download.client_block == download.current_block {
            return idle;
        }
        if download.xmit_block == download.current_block {
            // The whole window went unacknowledged: resend
            // from the client block after a second's silence.
            if now.wrapping_sub(download.send_time) > 1000 {
                download.xmit_block = download.client_block;
            } else {
                return idle;
            }
        }
        let window = download.blocks.len() as i32;
        let block_number = download.xmit_block;
        let index = block_number.rem_euclid(window) as usize;
        let block_size = download.blocks[index].size;
        let block_data = download.blocks[index].data.clone();
        let file_size = download.size;
        let mut out = Outgoing::new();
        out.long(self.seats()[seat].reliable.last_client_command);
        out.byte(svc::DOWNLOAD);
        out.short(block_number);
        if block_number == 0 {
            out.long(file_size);
        }
        out.short(block_size);
        if block_size > 0 {
            let mut data = block_data;
            data.resize(block_size as usize, 0);
            out.data(&data);
        }
        out.byte(svc::EOF);
        // The wrapper's own EOF, through the bitstream.
        out.byte(svc::EOF);
        let effects = alloc::vec![console(
            true,
            joined(&[
                b"clientDownload: ",
                itoa(seat as i32).as_slice(),
                b" : writing block ",
                itoa(block_number).as_slice(),
                b"\n",
            ]),
        )];
        let download = &mut self.seats_mut()[seat].download;
        download.xmit_block = download.xmit_block.wrapping_add(1);
        download.send_time = now;
        DownloadWrite::Block {
            effects,
            message: out.bytes().to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::Paks;
    use crate::server::SeatState;
    use alloc::format;
    use alloc::string::String;

    fn server() -> Server {
        let mut server = Server::new();
        server.resize(4, 0);
        let slot = &mut server.seats_mut()[1];
        slot.state = SeatState::Primed;
        slot.name = b"player".to_vec();
        slot.purity.authentic = 7;
        slot.timing.last_snapshot_at = 1234;
        server
    }

    fn expectation() -> Expectation<'static> {
        Expectation {
            game: Some((111, -222)),
            loaded: b"111 -222 333 ",
            feed: 777,
            feed_server_id: 30,
        }
    }

    fn honest_words(server_id: i32) -> Vec<String> {
        let count = 777 ^ 111 ^ -222 ^ 333 ^ 3;
        format!("{server_id} 111 -222 @ 111 -222 333 {count}")
            .split(' ')
            .map(String::from)
            .collect()
    }

    fn refs(words: &[String]) -> Vec<&[u8]> {
        words.iter().map(|w| w.as_bytes()).collect()
    }

    fn console_texts(effects: &[SeatEffect]) -> Vec<(bool, Vec<u8>)> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                SeatEffect::Console(line) => Some((line.developer, line.text.clone())),
                _ => None,
            })
            .collect()
    }

    /// Decodes one composed download message with the codec,
    /// as a client reads it: the fields C wrote, in order.
    fn decode(message: &[u8]) -> (i32, i32, i32, Option<i32>, i32, Vec<u8>) {
        let mut reader = netcode::Reader {
            data: message,
            framing: netcode::Framing::Compressed,
            bit: 0,
            position: 0,
        };
        let last = reader.long().unwrap();
        let op = i32::from(reader.byte().unwrap());
        let block = i32::from(reader.short().unwrap());
        let size = if block == 0 {
            Some(reader.long().unwrap())
        } else {
            None
        };
        // A refusal (size -1) has no block-size short: the
        // text follows the size (sv_client.c:1198).
        if size == Some(-1) {
            let text = reader.text(netcode::TextEnd::Terminator).collect();
            return (last, op, block, size, -1, text);
        }
        let block_size = i32::from(reader.short().unwrap());
        let mut data = Vec::new();
        if block_size > 0 {
            for _ in 0..block_size {
                data.push(reader.byte().unwrap_or(0));
            }
        }
        (last, op, block, size, block_size, data)
    }

    fn policy<'a>(referenced: &'a [u8], allow: i32, pure: bool) -> Policy<'a> {
        Policy {
            referenced,
            allow,
            pure,
            game: Paks {
                dir: b"baseoa",
                count: 9,
            },
            mission: Some(Paks {
                dir: b"missionpack",
                count: 4,
            }),
        }
    }

    #[test]
    fn cp_authentic_settles_the_verdict() {
        let mut server = server();
        let words = honest_words(30);
        let step = server.verify_paks(1, &refs(&words), &expectation());
        assert_eq!(
            step,
            UcmdStep::Done {
                effects: Vec::new()
            }
        );
        assert!(server.seats()[1].purity.got_cp);
        assert_eq!(server.seats()[1].purity.authentic, 1);
        assert_eq!(server.seats()[1].state, SeatState::Primed);
        assert_eq!(server.seats()[1].timing.last_snapshot_at, 1234);
    }

    #[test]
    fn cp_stale_is_ignored_with_its_line() {
        let mut server = server();
        let words = honest_words(29);
        let step = server.verify_paks(1, &refs(&words), &expectation());
        let UcmdStep::Done { effects } = step else {
            panic!("stale is done: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                true,
                b"ignoring outdated cp command from client player\n".to_vec()
            )]
        );
        assert!(!server.seats()[1].purity.got_cp);
        assert_eq!(server.seats()[1].purity.authentic, 7);
    }

    #[test]
    fn cp_unpure_snapshots_then_drops() {
        let mut server = server();
        let mut words = honest_words(30);
        words[1] = "999".into();
        let step = server.verify_paks(1, &refs(&words), &expectation());
        assert_eq!(
            step,
            UcmdStep::Drop {
                reason: b"Unpure Client. You may need to enable in-game downloads \
                         to connect to this server (set cl_allowDownload 1)"
                    .to_vec(),
                effects: alloc::vec![SeatEffect::SnapshotNow { seat: 1 }],
            }
        );
        assert!(server.seats()[1].purity.got_cp);
        assert_eq!(server.seats()[1].purity.authentic, 0);
        assert_eq!(server.seats()[1].state, SeatState::Active);
        assert_eq!(server.seats()[1].timing.last_snapshot_at, 0);
    }

    #[test]
    fn vdr_resets_the_verdict() {
        let mut server = server();
        server.seats_mut()[1].purity.got_cp = true;
        let step = server.reset_purity(1);
        assert_eq!(
            step,
            UcmdStep::Done {
                effects: Vec::new()
            }
        );
        assert_eq!(server.seats()[1].purity.authentic, 0);
        assert!(!server.seats()[1].purity.got_cp);
    }

    #[test]
    fn download_keeps_the_name_cut_and_closes_the_old() {
        let mut server = server();
        {
            let download = &mut server.seats_mut()[1].download;
            download.name = b"old.pk3".to_vec();
            download.handle = Some(9);
            download.blocks[0].data = alloc::vec![1, 2, 3];
            download.blocks[0].size = 3;
        }
        let long = alloc::vec![b'a'; 100];
        let step = server.begin_download(1, &long);
        assert_eq!(
            step,
            UcmdStep::Done {
                effects: alloc::vec![SeatEffect::CloseDownload {
                    seat: 1,
                    handle: Some(9)
                }]
            }
        );
        let download = &server.seats()[1].download;
        assert_eq!(download.name, alloc::vec![b'a'; 63]);
        assert_eq!(download.handle, None);
        assert!(download.blocks[0].data.is_empty());
        assert_eq!(download.blocks[0].size, 3, "stale size kept");
    }

    #[test]
    fn nextdl_advances_and_completes_on_the_eof_block() {
        let mut server = server();
        {
            let download = &mut server.seats_mut()[1].download;
            download.name = b"baseoa/map.pk3".to_vec();
            download.handle = Some(7);
            download.client_block = 2;
            download.blocks[2].size = 10;
            download.blocks[3].size = 0;
        }
        let step = server.next_download(1, 2, 5000);
        let UcmdStep::Done { effects } = step else {
            panic!("ack: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                true,
                b"clientDownload: 1 : client acknowledge of block 2\n".to_vec()
            )]
        );
        assert_eq!(server.seats()[1].download.client_block, 3);
        assert_eq!(server.seats()[1].download.send_time, 5000);

        let step = server.next_download(1, 3, 6000);
        let UcmdStep::Done { effects } = step else {
            panic!("complete: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [
                (
                    true,
                    b"clientDownload: 1 : client acknowledge of block 3\n".to_vec()
                ),
                (
                    false,
                    b"clientDownload: 1 : file \"baseoa/map.pk3\" completed\n".to_vec()
                ),
            ]
        );
        assert!(effects.contains(&SeatEffect::CloseDownload {
            seat: 1,
            handle: Some(7)
        }));
        assert!(server.seats()[1].download.name.is_empty());
        assert_eq!(server.seats()[1].download.handle, None);
    }

    #[test]
    fn nextdl_wrong_block_drops_broken_download() {
        let mut server = server();
        server.seats_mut()[1].download.client_block = 2;
        let step = server.next_download(1, 5, 5000);
        assert_eq!(
            step,
            UcmdStep::Drop {
                reason: b"broken download".to_vec(),
                effects: Vec::new(),
            }
        );
        assert_eq!(server.seats()[1].download.client_block, 2);
    }

    #[test]
    fn stopdl_aborts_with_its_line_and_closes() {
        let mut server = server();
        let step = server.stop_download(1);
        let UcmdStep::Done { effects } = step else {
            panic!("stopdl: {step:?}");
        };
        assert!(console_texts(&effects).is_empty(), "no download, no line");
        assert_eq!(
            effects,
            [SeatEffect::CloseDownload {
                seat: 1,
                handle: None
            }]
        );

        {
            let download = &mut server.seats_mut()[1].download;
            download.name = b"baseoa/map.pk3".to_vec();
            download.handle = Some(3);
        }
        let step = server.stop_download(1);
        let UcmdStep::Done { effects } = step else {
            panic!("stopdl: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                true,
                b"clientDownload: 1 : file \"baseoa/map.pk3\" aborted\n".to_vec()
            )]
        );
        assert!(effects.contains(&SeatEffect::CloseDownload {
            seat: 1,
            handle: Some(3)
        }));
        assert!(server.seats()[1].download.name.is_empty());
    }

    #[test]
    fn donedl_resends_unless_active() {
        let mut server = server();
        let step = server.done_download(1);
        let UcmdStep::ResendGamestate { effects } = step else {
            panic!("donedl: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(true, b"clientDownload: player Done\n".to_vec())]
        );
        server.seats_mut()[1].state = SeatState::Active;
        assert_eq!(
            server.done_download(1),
            UcmdStep::Done {
                effects: Vec::new()
            }
        );
    }

    #[test]
    fn voip_ignore_unignore_muteall_unmuteall() {
        let mut server = server();
        let argv = |words: &[&[u8]]| words.iter().map(|w| w.to_vec()).collect::<Vec<_>>();
        server.voice_command(1, &argv(&[b"voip", b"ignore", b"2"]));
        server.voice_command(1, &argv(&[b"voip", b"ignore", b"3junk"]));
        server.voice_command(1, &argv(&[b"voip", b"ignore", b"x"]));
        server.voice_command(1, &argv(&[b"voip", b"ignore", b"64"]));
        server.voice_command(1, &argv(&[b"voip", b"ignore"]));
        server.voice_command(1, &argv(&[b"voip", b"muteall"]));
        let voice = &server.seats()[1].voice;
        assert!(voice.ignore[2] && voice.ignore[3] && voice.muted_all);
        assert_eq!(voice.ignore.iter().filter(|&&i| i).count(), 2);
        server.voice_command(1, &argv(&[b"voip", b"unignore", b"2"]));
        server.voice_command(1, &argv(&[b"voip", b"unmuteall"]));
        server.voice_command(1, &argv(&[b"voip", b"bogus", b"3"]));
        server.voice_command(1, &argv(&[b"voip"]));
        let voice = &server.seats()[1].voice;
        assert!(!voice.ignore[2] && voice.ignore[3] && !voice.muted_all);
    }

    #[test]
    fn download_refusals_compose_the_block_zero_message() {
        let mut server = server();
        server.seats_mut()[1].reliable.last_client_command = 41;

        // Unreferenced.
        server.begin_download(1, b"other/map.pk3");
        let step = server.download_open_step(1, &policy(b"baseoa/map-exists", 1, true));
        let DownloadOpen::Refused { effects, message } = step else {
            panic!("refused: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                false,
                b"clientDownload: 1 : \"other/map.pk3\" is not referenced and cannot be downloaded.\n"
                    .to_vec()
            )]
        );
        let (last, op, block, size, block_size, text) = decode(&message);
        assert_eq!(
            (last, op, block, size, block_size),
            (41, svc::DOWNLOAD, 0, Some(-1), -1)
        );
        assert_eq!(
            text,
            b"File \"other/map.pk3\" is not referenced and cannot be downloaded."
        );
        assert!(server.seats()[1].download.name.is_empty());

        // Referenced but downloads disabled, pure wording.
        server.begin_download(1, b"baseoa/map-exists.pk3");
        let step = server.download_open_step(1, &policy(b"baseoa/map-exists", 0, true));
        let DownloadOpen::Refused { effects, message } = step else {
            panic!("refused: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                false,
                b"clientDownload: 1 : \"baseoa/map-exists.pk3\" download disabled\n".to_vec()
            )]
        );
        let (_, _, _, _, _, text) = decode(&message);
        assert!(
            text.starts_with(b"Could not download \"baseoa/map-exists.pk3\" because"),
            "{text:?}"
        );
        assert!(
            text.ends_with(b"connect to this pure server.\n"),
            "{text:?}"
        );

        // An id pak, referenced or not, is refused as one.
        server.begin_download(1, b"baseoa/pak3.pk3");
        let step = server.download_open_step(1, &policy(b"baseoa/pak3", 1, false));
        let DownloadOpen::Refused { message, .. } = step else {
            panic!("refused: {step:?}");
        };
        let (_, _, _, _, _, text) = decode(&message);
        assert_eq!(text, b"Cannot autodownload id pk3 file \"baseoa/pak3.pk3\"");

        // Servable: the host is asked to open the seat's name.
        server.begin_download(1, b"baseoa/map-exists.pk3");
        assert_eq!(
            server.download_open_step(1, &policy(b"baseoa/map-exists", 1, true)),
            DownloadOpen::Open {
                name: b"baseoa/map-exists.pk3".to_vec()
            }
        );
    }

    #[test]
    fn download_missing_file_is_the_missing_refusal() {
        let mut server = server();
        server.begin_download(1, b"baseoa/map.pk3");
        let step = server.settle_download_open(1, None, false);
        let DownloadOpen::Refused { effects, message } = step else {
            panic!("refused: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(
                false,
                b"clientDownload: 1 : \"baseoa/map.pk3\" file not found on server\n".to_vec()
            )]
        );
        let (_, _, _, size, _, text) = decode(&message);
        assert_eq!(size, Some(-1));
        assert_eq!(
            text,
            b"File \"baseoa/map.pk3\" not found on server for autodownloading.\n"
        );
        assert!(server.seats()[1].download.name.is_empty());
    }

    #[test]
    fn download_blocks_read_ahead_window_and_eof() {
        let mut server = server();
        server.begin_download(1, b"baseoa/map.pk3");
        assert_eq!(
            server.settle_download_open(1, Some((5, 2500)), true),
            DownloadOpen::Ready
        );
        let file: Vec<u8> = (0..2500).map(|i| (i % 251) as u8).collect();
        let mut at = 0usize;
        let mut read = |handle: u32, buffer: &mut [u8]| -> i32 {
            assert_eq!(handle, 5);
            let n = buffer.len().min(file.len() - at);
            buffer[..n].copy_from_slice(&file[at..at + n]);
            at += n;
            n as i32
        };
        // Block 0 carries the file size; the read-ahead has
        // already buffered the whole file and the EOF block.
        let step = server.write_download_block(1, 10_000, &mut read);
        let DownloadWrite::Block { effects, message } = step else {
            panic!("block: {step:?}");
        };
        assert_eq!(
            console_texts(&effects),
            [(true, b"clientDownload: 1 : writing block 0\n".to_vec())]
        );
        let (_, op, block, size, block_size, data) = decode(&message);
        assert_eq!(
            (op, block, size, block_size),
            (svc::DOWNLOAD, 0, Some(2500), 1024)
        );
        assert_eq!(data, file[..1024]);
        let download = &server.seats()[1].download;
        assert_eq!(download.count, 2500);
        assert_eq!(download.current_block, 4, "three data blocks and EOF");
        assert!(download.eof);
        assert_eq!(download.send_time, 10_000);

        // Later blocks carry no file size; the short final
        // block keeps its size; then the zero-size EOF block.
        for (want_block, want_size) in [(1, 1024), (2, 452), (3, 0)] {
            let step = server.write_download_block(1, 10_000, &mut read);
            let DownloadWrite::Block { message, .. } = step else {
                panic!("block {want_block}: {step:?}");
            };
            let (_, _, block, size, block_size, data) = decode(&message);
            assert_eq!((block, size, block_size), (want_block, None, want_size));
            assert_eq!(data.len(), want_size as usize);
        }
        // Everything is sent; unacknowledged silence within
        // the second is idle.
        assert_eq!(
            server.write_download_block(1, 10_500, &mut read),
            DownloadWrite::Idle {
                effects: Vec::new()
            }
        );
    }

    #[test]
    fn download_negative_read_forces_eof() {
        // Punch 3: FS_Read's packed arm can answer negative
        // (files.c:1571); C forces EOF on it (sv_client.c:1373)
        // and the EOF block then overwrites the negative size
        // with 0 at the same index, as here. Clamped to 0 at
        // the interface, the read instead buffered zero-size
        // blocks until the window filled and never EOFed.
        let mut server = server();
        server.begin_download(1, b"baseoa/map.pk3");
        server.settle_download_open(1, Some((5, 2500)), true);
        let mut read = |_handle: u32, _buffer: &mut [u8]| -> i32 { -5 };
        let step = server.write_download_block(1, 10_000, &mut read);
        let DownloadWrite::Block { message, .. } = step else {
            panic!("block: {step:?}");
        };
        let (_, op, block, size, block_size, data) = decode(&message);
        assert_eq!(
            (op, block, size, block_size),
            (svc::DOWNLOAD, 0, Some(2500), 0)
        );
        assert!(data.is_empty());
        assert_eq!(server.seats()[1].download.count, 2500);
        assert!(server.seats()[1].download.eof);
        assert_eq!(server.seats()[1].download.current_block, 1);
    }

    #[test]
    fn download_retransmits_after_a_second_unacknowledged() {
        let mut server = server();
        server.begin_download(1, b"baseoa/big.pk3");
        server.settle_download_open(1, Some((5, 1_000_000)), true);
        let mut read = |_handle: u32, buffer: &mut [u8]| -> i32 {
            buffer.fill(7);
            buffer.len() as i32
        };
        // The first write reads ahead a full window.
        let step = server.write_download_block(1, 10_000, &mut read);
        assert!(matches!(step, DownloadWrite::Block { .. }));
        assert_eq!(server.seats()[1].download.current_block, 48);
        assert_eq!(server.seats()[1].download.count, 48 * 1024);
        for _ in 1..48 {
            let step = server.write_download_block(1, 10_000, &mut read);
            assert!(matches!(step, DownloadWrite::Block { .. }), "{step:?}");
        }
        assert_eq!(server.seats()[1].download.xmit_block, 48);
        // Within the second: idle. Past it: retransmit from
        // the client block, block 0 with its file size again.
        assert_eq!(
            server.write_download_block(1, 10_999, &mut read),
            DownloadWrite::Idle {
                effects: Vec::new()
            }
        );
        let step = server.write_download_block(1, 11_001, &mut read);
        let DownloadWrite::Block { message, .. } = step else {
            panic!("retransmit: {step:?}");
        };
        let (_, _, block, size, block_size, data) = decode(&message);
        assert_eq!((block, size, block_size), (0, Some(1_000_000), 1024));
        assert!(data.iter().all(|&b| b == 7));
        assert_eq!(server.seats()[1].download.send_time, 11_001);
    }
}
