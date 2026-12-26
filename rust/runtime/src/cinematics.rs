//! Cinematic player (Emscripten removal E2.2b).
//!
//! Owns the handle table, timing, and the loop/hold/silent/
//! shader/system bits that `cl_cin.c` owns today, answering
//! UI and cgame `CIN_*` traps and the renderer shader
//! callbacks from Rust state. Decoding is
//! `idt3_formats::roq`; file bytes arrive through the VFS
//! read path; frames and audio leave as request values for
//! the renderer upload and raw PCM stream. Nothing here
//! calls retained C.
//!
//! Behavior contract is `cl_cin.c` lifecycle
//! (`CIN_PlayCinematic`, `CIN_RunCinematic`,
//! `CIN_StopCinematic`, `CIN_DrawCinematic`,
//! `CIN_SetExtents`) including `e_status` answers. Bits are
//! `q_shared.h` `CIN_system` 1, `CIN_loop` 2, `CIN_hold` 4,
//! `CIN_silent` 8, `CIN_shader` 16.
//!
//! Scaffold gaps the wiring slice must know about:
//! - `play` carries no extents and no clock. Extents default
//!   to `(0, 0, 0, 0)` until `set_extents`; the wiring slice
//!   calls it with the trap arguments right after `play`,
//!   as `CIN_PlayCinematic` does internally. Playback time
//!   starts at the first `run`, where C starts at play and
//!   restarts at the quad info chunk.
//! - `play` returns no requests, so a system cinematic's
//!   `AlterGameState { active: true }` queues and drains
//!   first on the next `run` or `stop` for that handle.
//! - There is no `cl_inGameVideo`/`playonwalls` input and
//!   no client-state input. The wiring slice owns the
//!   in-game-video cvar leg and the `CA_CINEMATIC` guards
//!   (`CIN_StopCinematic`/`CIN_RunCinematic` refuse a system
//!   cinematic when the client is not in cinematic state).
//!
//! Deliberate divergences from C, all where C state is
//! shared or stale:
//! - Slots decode independently. C has one global decoder
//!   state (`cin`, `currentHandle`); running a second handle
//!   resets the first (`CIN_RunCinematic` handle switch).
//!   Here every slot owns its decoder, so shader cinematics
//!   on several walls advance independently.
//! - A full table returns -1. C raises `ERR_DROP`
//!   (`CIN_HandleForVideo`); this API has no error channel.
//! - Bad stream bytes return -1 and consume no slot. C
//!   checks only file size and the RoQ id, and its shutdown
//!   path can leave the filename in the slot.
//! - `stop` before the first frame frees the slot and
//!   answers the alter-game-state leg. C returns `FMV_EOF`
//!   early when `buf` is still null, leaving state behind.
//! - Mono audio submits as the stereo buffer the decoder
//!   produced (`channels` 2). C passes `channels` 1 to
//!   `S_RawSamples` for the duplicated stereo buffer; the
//!   request here describes the buffer honestly and the
//!   wiring slice maps it onto the raw stream.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use formats::roq::{RoqDecoder, RoqFrame};

/// Playback bits, values matching `q_shared.h`.
pub const CIN_SYSTEM: i32 = 1;
pub const CIN_LOOP: i32 = 2;
pub const CIN_HOLD: i32 = 4;
pub const CIN_SILENT: i32 = 8;
pub const CIN_SHADER: i32 = 16;

/// `e_status` answers, values matching `q_shared.h`
/// (`FMV_IDLE` 0, `FMV_PLAY` 1, `FMV_EOF` 2). The scaffold
/// had Eof and Idle swapped against its own contract
/// comment; corrected here and flagged in the progress doc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CinStatus {
    Idle = 0,
    Play = 1,
    Eof = 2,
}

/// Work the host settles for the player, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CinRequest {
    /// Upload this frame for handle's next draw. Shader
    /// cinematics resample to 256x256 before upload, as C
    /// does; the resample itself is player work.
    UploadFrame { handle: i32, frame: RoqFrame },
    /// Submit decoded PCM to the raw stream. Silent
    /// cinematics never produce this.
    SubmitAudio {
        handle: i32,
        pcm: Vec<i16>,
        channels: u32,
        sample_rate: u32,
    },
    /// System cinematic started or ended: alter game state
    /// (key catcher, sound stop) as `cl_cin.c` does.
    AlterGameState { active: bool },
}

/// `MAX_VIDEO_HANDLES` in `cl_cin.c`.
const MAX_VIDEO_HANDLES: usize = 16;

/// What the lookahead found after the last decoded frame.
/// The player peeks one frame ahead so clean end of stream
/// and decode errors surface in the same `run` that decoded
/// the final frame, matching C reading the next chunk
/// header inside `RoQInterrupt`.
enum Pending {
    Frame(RoqFrame),
    End,
    Failed,
}

struct Slot {
    /// Normalized name: `video/` prefixed when the play
    /// argument had no slash, as `CIN_PlayCinematic` does.
    name: String,
    bits: i32,
    /// Stream bytes kept for loop restart (`RoQReset`
    /// reopens the file; here the decoder restarts over the
    /// same bytes).
    bytes: Rc<[u8]>,
    decoder: RoqDecoder<'static>,
    status: CinStatus,
    /// Playback start, set at first `run` and at loop
    /// restart. `None` until then.
    start_ms: Option<i32>,
    last_ms: i32,
    /// Frames decoded in this pass (`numQuads`).
    frames: i64,
    pending: Option<Pending>,
    extents: (i32, i32, i32, i32),
    /// Uploaded frame size for draw, once a frame exists.
    frame_size: Option<(u32, u32)>,
    /// Requests queued outside `run`/`stop` return paths
    /// (the system start leg from `play`).
    queued: Vec<CinRequest>,
}

impl Slot {
    fn looping(&self) -> bool {
        self.bits & CIN_LOOP != 0
    }
    fn hold(&self) -> bool {
        self.bits & CIN_HOLD != 0
    }
    fn silent(&self) -> bool {
        self.bits & CIN_SILENT != 0
    }
    fn shader(&self) -> bool {
        self.bits & CIN_SHADER != 0
    }
    fn system(&self) -> bool {
        self.bits & CIN_SYSTEM != 0
    }

    fn ensure_pending(&mut self) {
        if self.pending.is_none() {
            self.pending = Some(match self.decoder.next_frame() {
                Ok(Some(frame)) => Pending::Frame(frame),
                Ok(None) => Pending::End,
                Err(_) => Pending::Failed,
            });
        }
    }

    /// `RoQReset`: restart the stream, timing from `now_ms`.
    /// C lands in `FMV_LOOPED`, which `CIN_RunCinematic`
    /// immediately reports as play and does not decode past
    /// in the same call; callers here break out likewise.
    fn restart(&mut self, now_ms: i32) {
        // The bytes validated at play, so restart cannot
        // fail header validation.
        self.decoder =
            RoqDecoder::from_owned(self.bytes.to_vec()).expect("stream bytes validated at play");
        self.status = CinStatus::Play;
        self.start_ms = Some(now_ms);
        self.last_ms = now_ms;
        self.frames = 0;
        self.pending = None;
    }
}

/// Handle table and playback state. Handles are the small
/// integers guests already pass through traps; -1 is the
/// failure answer, as in C.
pub struct Cinematics {
    slots: Vec<Option<Slot>>,
}

impl Default for Cinematics {
    fn default() -> Self {
        Self::new()
    }
}

impl Cinematics {
    pub fn new() -> Self {
        Cinematics {
            slots: (0..MAX_VIDEO_HANDLES).map(|_| None).collect(),
        }
    }

    fn slot(&mut self, handle: i32) -> Option<&mut Slot> {
        usize::try_from(handle)
            .ok()
            .and_then(|index| self.slots.get_mut(index))
            .and_then(|slot| slot.as_mut())
    }

    /// `CIN_PlayCinematic`: start `name` from `bytes` with
    /// playback `bits`. Returns the handle, or -1 when the
    /// stream cannot play.
    ///
    /// Reuse rule, exactly as C: a non-system play whose
    /// normalized name matches a live slot returns that
    /// handle and ignores the new bits and bytes. A system
    /// play always takes a fresh slot, duplicates included.
    /// The slot is the first free index; a full table is -1
    /// here where C raises `ERR_DROP`. Empty or non-RoQ
    /// bytes are -1 and consume no slot, where C checks file
    /// size and the RoQ id only.
    pub fn normalized_name(name: &str) -> String {
        if name.contains('/') || name.contains('\\') {
            name.to_string()
        } else {
            alloc::format!("video/{name}")
        }
    }

    pub fn play(&mut self, name: &str, bits: i32, bytes: Vec<u8>) -> i32 {
        let name = Self::normalized_name(name);
        if bits & CIN_SYSTEM == 0 {
            for (index, slot) in self.slots.iter().enumerate() {
                if let Some(slot) = slot
                    && slot.name == name
                {
                    return index as i32;
                }
            }
        }
        let Some(index) = self.slots.iter().position(|slot| slot.is_none()) else {
            return -1;
        };
        if bytes.is_empty() {
            return -1;
        }
        let decoder = match RoqDecoder::from_owned(bytes.clone()) {
            Ok(decoder) => decoder,
            Err(_) => return -1,
        };
        let mut queued = Vec::new();
        if bits & CIN_SYSTEM != 0 {
            // `clc.state = CA_CINEMATIC` at play; queued
            // because `play` returns no requests.
            queued.push(CinRequest::AlterGameState { active: true });
        }
        self.slots[index] = Some(Slot {
            name,
            bits,
            bytes: Rc::from(bytes.into_boxed_slice()),
            decoder,
            status: CinStatus::Play,
            start_ms: None,
            last_ms: 0,
            frames: 0,
            pending: None,
            extents: (0, 0, 0, 0),
            frame_size: None,
            queued,
        });
        index as i32
    }

    /// `CIN_RunCinematic`: advance handle to `now_ms`,
    /// returning status and the requests that fell due.
    ///
    /// Timing is C's, hardcoded: due frames are
    /// `elapsed_ms * 3 / 100` (30 fps) whatever the stream
    /// declares; `roqFPS` is stored in C and never used for
    /// pacing. Catch-up decodes every due frame in one call.
    /// A shader cinematic whose last run was over 100 ms ago
    /// shifts its start by the gap instead of catching up
    /// (`CIN_RunCinematic` shader leg). Clean end of stream
    /// holds (`Idle`, last frame stays drawable), loops
    /// (restart, `Play`, nothing more decoded this call), or
    /// ends (`Eof`, slot freed, alter-game-state leg when
    /// system), in that precedence, as `RoQInterrupt` orders
    /// hold before loop. A decode error ends or loops the
    /// same way without the hold leg, as C's unknown-chunk
    /// `FMV_EOF` does.
    pub fn run(&mut self, handle: i32, now_ms: i32) -> (CinStatus, Vec<CinRequest>) {
        let Some(slot) = self.slot(handle) else {
            return (CinStatus::Eof, Vec::new());
        };
        let mut requests = core::mem::take(&mut slot.queued);
        if slot.status == CinStatus::Idle {
            return (CinStatus::Idle, requests);
        }
        let start = *slot.start_ms.get_or_insert(now_ms);
        if slot.shader() && (now_ms - slot.last_ms).abs() > 100 && slot.frames > 0 {
            // Pause across the gap: shift start so elapsed
            // stands still. C applies this whenever the gap
            // exceeds 100 ms, including before the first
            // frame, where its lastTime is the play time;
            // here last_ms is only meaningful after a run,
            // so the leg arms once frames exist.
            let shifted = start + (now_ms - slot.last_ms);
            slot.start_ms = Some(shifted);
        }
        slot.last_ms = now_ms;
        let start = slot.start_ms.unwrap_or(now_ms);
        // C: tfps = elapsed * 3 / 100, integer division.
        let due = (i64::from(now_ms - start) * 3) / 100;

        while slot.frames < due {
            slot.ensure_pending();
            match slot.pending.take() {
                Some(Pending::Frame(mut frame)) => {
                    slot.frames += 1;
                    if !slot.silent() && !frame.pcm.is_empty() {
                        requests.push(CinRequest::SubmitAudio {
                            handle,
                            pcm: core::mem::take(&mut frame.pcm),
                            channels: frame.channels,
                            sample_rate: frame.sample_rate,
                        });
                    }
                    frame.pcm.clear();
                    let frame = if slot.shader() {
                        resample_256(frame)
                    } else {
                        frame
                    };
                    slot.frame_size = Some((frame.width, frame.height));
                    requests.push(CinRequest::UploadFrame { handle, frame });
                    // Peek so end of stream lands in this call.
                    slot.ensure_pending();
                    if matches!(slot.pending, Some(Pending::Frame(_))) {
                        continue;
                    }
                    // End or failure right after a frame:
                    // settle it now, below.
                    break;
                }
                Some(Pending::End) => {
                    if slot.hold() {
                        slot.status = CinStatus::Idle;
                        return (CinStatus::Idle, requests);
                    }
                    if slot.looping() {
                        slot.restart(now_ms);
                        return (CinStatus::Play, requests);
                    }
                    return self.finish(handle, requests);
                }
                Some(Pending::Failed) => {
                    if slot.looping() {
                        slot.restart(now_ms);
                        return (CinStatus::Play, requests);
                    }
                    return self.finish(handle, requests);
                }
                None => unreachable!("ensure_pending fills pending"),
            }
        }
        // The peek after the last due frame may have found
        // the end; settle it in this call like C does when
        // RoQPlayed reaches the file size.
        match slot.pending.take() {
            Some(Pending::End) => {
                if slot.hold() {
                    slot.status = CinStatus::Idle;
                    (CinStatus::Idle, requests)
                } else if slot.looping() {
                    slot.restart(now_ms);
                    (CinStatus::Play, requests)
                } else {
                    self.finish(handle, requests)
                }
            }
            Some(Pending::Failed) => {
                if slot.looping() {
                    slot.restart(now_ms);
                    (CinStatus::Play, requests)
                } else {
                    self.finish(handle, requests)
                }
            }
            other => {
                slot.pending = other;
                (CinStatus::Play, requests)
            }
        }
    }

    /// End of stream or stop: free the slot, answer the
    /// alter-game-state leg for system cinematics
    /// (`RoQShutdown` disconnect and nextmap legs are the
    /// wiring slice's, driven by this request).
    fn finish(
        &mut self,
        handle: i32,
        mut requests: Vec<CinRequest>,
    ) -> (CinStatus, Vec<CinRequest>) {
        if let Ok(index) = usize::try_from(handle)
            && let Some(slot) = self.slots.get_mut(index).and_then(|slot| slot.take())
        {
            let system = slot.system();
            requests.extend(slot.queued);
            if system {
                requests.push(CinRequest::AlterGameState { active: false });
            }
        }
        (CinStatus::Eof, requests)
    }

    /// `CIN_StopCinematic`. Invalid or already-ended handles
    /// answer `Eof` with no requests, as C does. Stopping a
    /// held (`Idle`) cinematic frees it; C reaches the same
    /// shutdown because stop sets `FMV_EOF` first.
    pub fn stop(&mut self, handle: i32) -> (CinStatus, Vec<CinRequest>) {
        if self.slot(handle).is_none() {
            return (CinStatus::Eof, Vec::new());
        }
        self.finish(handle, Vec::new())
    }

    /// `CIN_SetExtents`: draw rectangle for handle. Invalid
    /// handles are a no-op, as in C. Extents survive loop
    /// restart and hold; C also marks the slot dirty, which
    /// here only matters to the wiring slice's draw leg.
    pub fn set_extents(&mut self, handle: i32, x: i32, y: i32, w: i32, h: i32) {
        if let Some(slot) = self.slot(handle) {
            slot.extents = (x, y, w, h);
        }
    }

    /// `CIN_SetLooping`: toggle the loop bit on a live slot.
    /// Invalid handles are a no-op, as in C.
    pub fn set_looping(&mut self, handle: i32, looping: bool) {
        if let Some(slot) = self.slot(handle) {
            if looping {
                slot.bits |= CIN_LOOP;
            } else {
                slot.bits &= !CIN_LOOP;
            }
        }
    }

    /// Extents and current frame size for draw, when handle
    /// has a frame ready. Frame size is the uploaded size:
    /// native dimensions, or 256x256 for shader cinematics.
    /// A held cinematic keeps answering with its last frame;
    /// an ended one answers `None`, matching the
    /// `CIN_DrawCinematic` status guard.
    pub fn draw_info(&self, handle: i32) -> Option<(i32, i32, i32, i32, u32, u32)> {
        let index = usize::try_from(handle).ok()?;
        let slot = self.slots.get(index)?.as_ref()?;
        let (width, height) = slot.frame_size?;
        let (x, y, w, h) = slot.extents;
        Some((x, y, w, h, width, height))
    }

    pub fn status(&self, handle: i32) -> CinStatus {
        let Ok(index) = usize::try_from(handle) else {
            return CinStatus::Eof;
        };
        self.slots
            .get(index)
            .and_then(|s| s.as_ref())
            .map_or(CinStatus::Eof, |s| s.status)
    }
    pub fn is_system(&self, handle: i32) -> bool {
        let Ok(index) = usize::try_from(handle) else {
            return false;
        };
        self.slots
            .get(index)
            .and_then(|s| s.as_ref())
            .is_some_and(|s| s.system())
    }
    pub fn is_shader(&self, handle: i32) -> bool {
        let Ok(index) = usize::try_from(handle) else {
            return false;
        };
        self.slots
            .get(index)
            .and_then(|s| s.as_ref())
            .is_some_and(|s| s.shader())
    }
    /// CIN_CloseAllVideos: stop every live handle in order.
    pub fn close_all(&mut self) -> Vec<CinRequest> {
        let mut requests = Vec::new();
        for handle in 0..MAX_VIDEO_HANDLES as i32 {
            if self.status(handle) != CinStatus::Eof || self.name(handle).is_some() {
                let (_, mut req) = self.stop(handle);
                requests.append(&mut req);
            }
        }
        requests
    }

    /// Name of a live handle, for diagnostics and the
    /// `cinematic` command leg. The normalized name, with
    /// the `video/` prefix C adds.
    pub fn name(&self, handle: i32) -> Option<String> {
        let index = usize::try_from(handle).ok()?;
        self.slots
            .get(index)?
            .as_ref()
            .map(|slot| slot.name.clone())
    }
}

/// `CIN_ResampleCinematic`: resample to 256x256. C branches
/// on integer ratios `xm = width/256`, `ym = height/256`:
/// 2x2 averages each 2x2 block of bytes, 2x1 averages
/// horizontal pairs, everything else nearest-samples at
/// `(ix*xm, iy*ym)` with a stride that assumes 256 or 512
/// wide sources. Here the same branch math runs over the
/// real stride, clamped to the frame; for the sizes C
/// actually resamples (512x512, 512x256, 256x256) the
/// results are byte-identical.
fn resample_256(frame: RoqFrame) -> RoqFrame {
    let (width, height) = (frame.width as usize, frame.height as usize);
    let xm = width / 256;
    let ym = height / 256;
    let mut rgba = vec![0u8; 256 * 256 * 4];
    let byte = |x: usize, y: usize, channel: usize| -> u32 {
        let x = x.min(width.saturating_sub(1));
        let y = y.min(height.saturating_sub(1));
        u32::from(frame.rgba[(y * width + x) * 4 + channel])
    };
    for iy in 0..256 {
        for ix in 0..256 {
            for channel in 0..4 {
                let value = if xm == 2 && ym == 2 {
                    (byte(ix * 2, iy * 2, channel)
                        + byte(ix * 2 + 1, iy * 2, channel)
                        + byte(ix * 2, iy * 2 + 1, channel)
                        + byte(ix * 2 + 1, iy * 2 + 1, channel))
                        >> 2
                } else if xm == 2 && ym == 1 {
                    (byte(ix * 2, iy, channel) + byte(ix * 2 + 1, iy, channel)) >> 1
                } else {
                    byte(ix * xm, iy * ym, channel)
                };
                rgba[(iy * 256 + ix) * 4 + channel] = value as u8;
            }
        }
    }
    RoqFrame {
        width: 256,
        height: 256,
        rgba,
        pcm: frame.pcm,
        channels: frame.channels,
        sample_rate: frame.sample_rate,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic RoQ encoder, same chunk layout as the
    // formats fixtures: u16 id, 24-bit size plus an ignored
    // byte, u16 flags, payload.
    fn chunk(id: u16, flags: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn info(width: u16, height: u16) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend_from_slice(&width.to_le_bytes());
        payload.extend_from_slice(&height.to_le_bytes());
        payload.extend_from_slice(&8u16.to_le_bytes());
        payload.extend_from_slice(&4u16.to_le_bytes());
        chunk(0x1001, 0, &payload)
    }

    fn codebook_one(y: u8) -> Vec<u8> {
        chunk(0x1002, 0x0101, &[y, y, y, y, 128, 128, 0, 0, 0, 0])
    }

    /// 16x16 frame of four 8x8 codebook blits, entry 0.
    fn solid_frame() -> Vec<u8> {
        // Codes [2,2,2,2] packed from the top, args follow.
        let word: u16 = (2 << 14) | (2 << 12) | (2 << 10) | (2 << 8);
        let mut payload = word.to_le_bytes().to_vec();
        payload.extend_from_slice(&[0, 0, 0, 0]);
        chunk(0x1011, 0, &payload)
    }

    /// Stream of solid 16x16 frames at the given luma
    /// values, declared fps 15 to prove pacing ignores it.
    fn stream(lumas: &[u8]) -> Vec<u8> {
        let mut out = chunk(0x1084, 15, &[]);
        out.extend_from_slice(&info(16, 16));
        for &y in lumas {
            out.extend_from_slice(&codebook_one(y));
            out.extend_from_slice(&solid_frame());
        }
        out
    }

    fn uploads(requests: &[CinRequest]) -> Vec<&RoqFrame> {
        requests
            .iter()
            .filter_map(|request| match request {
                CinRequest::UploadFrame { frame, .. } => Some(frame),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn play_run_stop_lifecycle_and_timing() {
        let mut cin = Cinematics::new();
        let handle = cin.play("intro", 0, stream(&[128, 255]));
        assert_eq!(handle, 0);
        assert_eq!(cin.name(handle).as_deref(), Some("video/intro"));
        assert_eq!(cin.draw_info(handle), None);
        // First run starts the clock; nothing due at 0 or
        // 33 ms (due = elapsed*3/100, hardcoded 30 fps even
        // though the stream declares 15).
        let (status, requests) = cin.run(handle, 1000);
        assert_eq!(status, CinStatus::Play);
        assert!(requests.is_empty());
        let (status, requests) = cin.run(handle, 1033);
        assert_eq!(status, CinStatus::Play);
        assert!(requests.is_empty());
        // 34 ms: first frame due. Y=128 neutral chroma is
        // (129,128,129) through the C tables.
        let (status, requests) = cin.run(handle, 1034);
        assert_eq!(status, CinStatus::Play);
        let frames = uploads(&requests);
        assert_eq!(frames.len(), 1);
        assert_eq!(&frames[0].rgba[0..4], &[129, 128, 129, 255]);
        assert_eq!(cin.draw_info(handle), Some((0, 0, 0, 0, 16, 16)));
        // Catch-up: at 1200 ms six frames are due, one
        // remains, then end of stream settles in the call.
        let (status, requests) = cin.run(handle, 1200);
        assert_eq!(status, CinStatus::Eof);
        let frames = uploads(&requests);
        assert_eq!(frames.len(), 1);
        assert_eq!(&frames[0].rgba[0..4], &[255, 255, 255, 255]);
        // Slot freed: name and draw are gone, stop and run
        // answer Eof quietly.
        assert_eq!(cin.name(handle), None);
        assert_eq!(cin.draw_info(handle), None);
        assert_eq!(cin.stop(handle), (CinStatus::Eof, Vec::new()));
        assert_eq!(cin.run(handle, 2000).0, CinStatus::Eof);
    }

    #[test]
    fn loop_wraps_and_hold_idles() {
        let mut cin = Cinematics::new();
        let handle = cin.play("video/loop.roq", CIN_LOOP, stream(&[128, 255]));
        cin.run(handle, 0);
        // Both frames due by 100 ms; the wrap settles in
        // the same call and decodes nothing past it.
        let (status, requests) = cin.run(handle, 100);
        assert_eq!(status, CinStatus::Play);
        assert_eq!(uploads(&requests).len(), 2);
        // Restart timing: nothing due at the wrap instant,
        // first frame again 34 ms later.
        let (_, requests) = cin.run(handle, 100);
        assert!(requests.is_empty());
        let (status, requests) = cin.run(handle, 134);
        assert_eq!(status, CinStatus::Play);
        let frames = uploads(&requests);
        assert_eq!(frames.len(), 1);
        assert_eq!(&frames[0].rgba[0..4], &[129, 128, 129, 255]);
        assert_eq!(cin.stop(handle).0, CinStatus::Eof);

        // Hold beats loop, as RoQInterrupt orders it.
        let handle = cin.play("hold", CIN_HOLD | CIN_LOOP, stream(&[128]));
        cin.run(handle, 0);
        let (status, requests) = cin.run(handle, 100);
        assert_eq!(status, CinStatus::Idle);
        assert_eq!(uploads(&requests).len(), 1);
        // Held frame stays drawable and named; run idles.
        assert_eq!(cin.draw_info(handle), Some((0, 0, 0, 0, 16, 16)));
        assert_eq!(cin.name(handle).as_deref(), Some("video/hold"));
        assert_eq!(cin.run(handle, 5000), (CinStatus::Idle, Vec::new()));
        assert_eq!(cin.stop(handle).0, CinStatus::Eof);
        assert_eq!(cin.name(handle), None);
    }

    #[test]
    fn system_alter_game_state_queues_from_play() {
        let mut cin = Cinematics::new();
        let handle = cin.play("intro", CIN_SYSTEM | CIN_HOLD, stream(&[128]));
        // Start leg drains first on the first run.
        let (status, requests) = cin.run(handle, 0);
        assert_eq!(status, CinStatus::Play);
        assert_eq!(requests, vec![CinRequest::AlterGameState { active: true }]);
        // Hold at end: no end leg until stop.
        let (status, requests) = cin.run(handle, 100);
        assert_eq!(status, CinStatus::Idle);
        assert_eq!(uploads(&requests).len(), 1);
        let (status, requests) = cin.stop(handle);
        assert_eq!(status, CinStatus::Eof);
        assert_eq!(requests, vec![CinRequest::AlterGameState { active: false }]);

        // Stop before any run: both legs, in order.
        let handle = cin.play("intro", CIN_SYSTEM, stream(&[128]));
        let (status, requests) = cin.stop(handle);
        assert_eq!(status, CinStatus::Eof);
        assert_eq!(
            requests,
            vec![
                CinRequest::AlterGameState { active: true },
                CinRequest::AlterGameState { active: false },
            ]
        );

        // Natural end without hold answers the end leg.
        let handle = cin.play("intro", CIN_SYSTEM, stream(&[128]));
        cin.run(handle, 0);
        let (status, requests) = cin.run(handle, 100);
        assert_eq!(status, CinStatus::Eof);
        assert_eq!(
            requests.last(),
            Some(&CinRequest::AlterGameState { active: false })
        );
    }

    #[test]
    fn silent_suppresses_audio_and_mono_submits_stereo() {
        // Mono chunk before the frame: predictor 0, bytes
        // [10, 128+5] decode to 100, 75 duplicated stereo.
        let mut bytes = chunk(0x1084, 30, &[]);
        bytes.extend_from_slice(&info(16, 16));
        bytes.extend_from_slice(&codebook_one(128));
        bytes.extend_from_slice(&chunk(0x1020, 0, &[10, 128 + 5]));
        bytes.extend_from_slice(&solid_frame());

        let mut cin = Cinematics::new();
        let handle = cin.play("loud", 0, bytes.clone());
        cin.run(handle, 0);
        let (_, requests) = cin.run(handle, 100);
        // Audio first, then the frame, as the chunk order
        // submits in C. Channels 2 describes the duplicated
        // buffer; C passes 1 to S_RawSamples.
        assert_eq!(
            requests[0],
            CinRequest::SubmitAudio {
                handle,
                pcm: vec![100, 100, 75, 75],
                channels: 2,
                sample_rate: 22050,
            }
        );
        assert_eq!(uploads(&requests).len(), 1);
        assert!(uploads(&requests)[0].pcm.is_empty());

        let handle = cin.play("quiet", CIN_SILENT, bytes);
        cin.run(handle, 0);
        let (_, requests) = cin.run(handle, 100);
        assert_eq!(requests.len(), 1);
        assert_eq!(uploads(&requests).len(), 1);
    }

    #[test]
    fn shader_resamples_to_256_and_pauses_across_gaps() {
        let mut cin = Cinematics::new();
        let handle = cin.play("wall", CIN_SHADER | CIN_LOOP, stream(&[128, 128, 128]));
        cin.run(handle, 0);
        let (_, requests) = cin.run(handle, 34);
        let frames = uploads(&requests);
        assert_eq!((frames[0].width, frames[0].height), (256, 256));
        assert_eq!(frames[0].rgba.len(), 256 * 256 * 4);
        assert_eq!(&frames[0].rgba[0..4], &[129, 128, 129, 255]);
        assert_eq!(cin.draw_info(handle), Some((0, 0, 0, 0, 256, 256)));
        // Gap over 100 ms pauses instead of catching up:
        // at 5000 ms only the next frame falls due after
        // the shift, not the whole backlog.
        let (status, requests) = cin.run(handle, 5000);
        assert_eq!(status, CinStatus::Play);
        assert!(uploads(&requests).len() <= 1);
    }

    #[test]
    fn resample_math_matches_c_branches() {
        // 512x512: 2x2 byte average. Pixel value encodes x
        // so output ix averages source 2ix and 2ix+1.
        let mut rgba = vec![0u8; 512 * 512 * 4];
        for y in 0..512 {
            for x in 0..512 {
                let at = (y * 512 + x) * 4;
                rgba[at] = (x % 256) as u8;
                rgba[at + 3] = 255;
            }
        }
        let frame = RoqFrame {
            width: 512,
            height: 512,
            rgba,
            pcm: Vec::new(),
            channels: 2,
            sample_rate: 22050,
        };
        let out = resample_256(frame);
        // ix=10 averages 20,21,20,21 >> 2 = 20.
        assert_eq!(out.rgba[10 * 4], 20);
        // ix=200 averages 144,145 (400,401 mod 256) >> 2
        // per byte pair: (144+145+144+145)>>2 = 144.
        assert_eq!(out.rgba[200 * 4], 144);

        // 512x256: horizontal pair average >> 1.
        let mut rgba = vec![0u8; 512 * 256 * 4];
        for y in 0..256 {
            for x in 0..512 {
                rgba[(y * 512 + x) * 4] = (x % 256) as u8;
            }
        }
        let frame = RoqFrame {
            width: 512,
            height: 256,
            rgba,
            pcm: Vec::new(),
            channels: 2,
            sample_rate: 22050,
        };
        let out = resample_256(frame);
        assert_eq!(out.rgba[10 * 4], 20);
        assert_eq!(out.rgba[200 * 4], 144);
    }

    #[test]
    fn handle_reuse_rules_and_bad_bytes() {
        let mut cin = Cinematics::new();
        assert_eq!(cin.play("bad", 0, Vec::new()), -1);
        assert_eq!(cin.play("bad", 0, b"not roq at all".to_vec()), -1);
        // Bad plays consumed no slot.
        let first = cin.play("a", 0, stream(&[128]));
        assert_eq!(first, 0);
        // Non-system replay of a live name reuses the
        // handle and ignores new bits and bytes.
        assert_eq!(cin.play("a", CIN_LOOP, stream(&[255])), first);
        assert_eq!(cin.play("video/a", 0, stream(&[255])), first);
        // System play always takes a fresh slot.
        let system = cin.play("a", CIN_SYSTEM, stream(&[128]));
        assert_eq!(system, 1);
        // Backslash counts as a path separator, no prefix.
        let other = cin.play("video\\b", 0, stream(&[128]));
        assert_eq!(cin.name(other).as_deref(), Some("video\\b"));
        // Freed slot is the first reused.
        cin.stop(first);
        assert_eq!(cin.play("c", 0, stream(&[128])), first);
        // Full table: -1 where C raises ERR_DROP.
        let mut cin = Cinematics::new();
        for _ in 0..MAX_VIDEO_HANDLES {
            assert!(cin.play("x", CIN_SYSTEM, stream(&[128])) >= 0);
        }
        assert_eq!(cin.play("x", CIN_SYSTEM, stream(&[128])), -1);
    }

    #[test]
    fn extents_default_set_and_invalid() {
        let mut cin = Cinematics::new();
        let handle = cin.play("intro", 0, stream(&[128]));
        cin.set_extents(handle, 10, 20, 640, 480);
        cin.set_extents(-1, 1, 1, 1, 1);
        cin.set_extents(99, 1, 1, 1, 1);
        cin.run(handle, 0);
        cin.run(handle, 100);
        // Ended in that run; extents die with the slot.
        assert_eq!(cin.draw_info(handle), None);

        let handle = cin.play("intro", CIN_HOLD, stream(&[128]));
        cin.run(handle, 0);
        cin.run(handle, 34);
        assert_eq!(cin.draw_info(handle), Some((0, 0, 0, 0, 16, 16)));
        cin.set_extents(handle, 10, 20, 640, 480);
        assert_eq!(cin.draw_info(handle), Some((10, 20, 640, 480, 16, 16)));
    }

    #[test]
    fn decode_error_ends_or_loops_without_hold() {
        // Valid signature, then an unknown chunk id.
        let mut bytes = chunk(0x1084, 30, &[]);
        bytes.extend_from_slice(&chunk(0x9999, 0, &[]));
        let mut cin = Cinematics::new();
        let handle = cin.play("broken", CIN_HOLD, bytes.clone());
        cin.run(handle, 0);
        // Hold does not save a decode error.
        assert_eq!(cin.run(handle, 100).0, CinStatus::Eof);
        assert_eq!(cin.name(handle), None);

        let handle = cin.play("broken", CIN_LOOP, bytes);
        cin.run(handle, 0);
        assert_eq!(cin.run(handle, 100).0, CinStatus::Play);
        // Restarted stream fails again on its own schedule.
        assert_eq!(cin.run(handle, 100).0, CinStatus::Play);
        assert_eq!(cin.run(handle, 200).0, CinStatus::Play);
        assert_eq!(cin.stop(handle).0, CinStatus::Eof);
    }

    #[test]
    fn status_values_match_q_shared() {
        assert_eq!(CinStatus::Idle as i32, 0);
        assert_eq!(CinStatus::Play as i32, 1);
        assert_eq!(CinStatus::Eof as i32, 2);
    }
}
