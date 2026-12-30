//! E4.6 shim settlement values beside the C bodies.
//!
//! The renderer, server, and client shims (`tr_rust.c`,
//! `sv_rust.c`, `cl_rust.c`, `cl_retained.c`, `net_retained.c`)
//! delete at the combined SDL and sound verdict plus this
//! slice. What can move without deleting anything lives here
//! as values the deletion slice settles directly:
//!
//! - Retained service handler ownership: every UI and cgame
//!   service trap still answered by `cl_retained.c` names the
//!   Rust subsystem that answers it after deletion, and the
//!   settlement shape it needs. Coverage tests pin the tables
//!   to the dispatch classification, so a trap cannot lose
//!   its owner silently. Key and argv traps already left the
//!   retained handler in this slice; they answer from the
//!   Rust input owner and `command_argv`.
//! - Cinematic direct sharing: the provisional-handle queue
//!   the C shim keeps for renderer plays that arrive under a
//!   Rust frame, as a Rust value. The flip gives the binder
//!   renderer handle and the client host one shared queue
//!   instance and deletes the three `idt3_c_ref_cin_*`
//!   crossings; no interior-mutable static is involved.
//! - AVI writer session: one generation-stamped handle the
//!   command, renderer, and sound hosts share, settling file
//!   legs as values in order. The flip wires the hosts to it
//!   and deletes `cl_avi.c` with the sound package.
//! - `q_math.c` and `q_shared.c`: the symbols that survive
//!   in the product link, each naming its deleting slice,
//!   with the pure ones as Rust values beside the C bodies.
//!   Guest QVM sources compile their own copies; that is
//!   guest code, not engine code, and stays.

use alloc::{string::String, vec::Vec};

#[cfg(feature = "legacy-qvm")]
use crate::client_game::ui::{UiTrapRoute, classify as classify_ui_trap};

/// Rust subsystem that answers one retained service trap
/// after the shim deletes, with the settlement it needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceOwner {
    /// Console cvar store (`runtime::cvars`), direct answer.
    Cvars,
    /// VFS plus storage contract (E4.2), file legs as values.
    Filesystem,
    /// Renderer scene and registration (`rust/render`).
    Renderer,
    /// Collision model (`rust/collision`), direct answer.
    Collision,
    /// Sound bank and background track (`rust/audio`).
    Sound,
    /// Cinematic player (`runtime::cinematics`).
    Cinematics,
    /// Host clock, clipboard, and real-time values.
    Host,
    /// Client session state values (`rust/client`).
    ClientState,
    /// Arena accounting (`runtime::engine_step` policy).
    Arena,
    /// Platform math facts, injected like the server trap
    /// facts so guest float bits match the C libm exactly.
    Math,
    /// Browser cache values, already Rust in the binder;
    /// only the storage leg remains.
    BrowserCache,
    /// PC parser (`rust/script`), already Rust for UI
    /// traps; cgame PC traps join it at deletion.
    PcParser,
}

/// Owner of one UI service trap, or `None` when dispatch
/// does not route it to the retained handler.
#[cfg(feature = "legacy-qvm")]
pub fn ui_service_owner(number: i32) -> Option<ServiceOwner> {
    use ServiceOwner as O;
    let (_, route) = classify_ui_trap(number)?;
    if route != UiTrapRoute::Service {
        return None;
    }
    Some(match number {
        2 | 42 | 64 => O::Host,
        3..=9 | 50 | 51 => O::Cvars,
        13..=17 | 86 => O::Filesystem,
        18..=29 | 55 | 56 | 80 => O::Renderer,
        31 | 32 | 62 | 63 => O::Sound,
        44 => O::ClientState,
        52 => O::Arena,
        71 | 72 => O::BrowserCache,
        103..=108 => O::Math,
        _ => return None,
    })
}

/// Owner of one cgame service trap, or `None` when dispatch
/// answers it in the domain or drops it as a bad trap.
#[cfg(feature = "legacy-qvm")]
pub fn cgame_service_owner(number: i32) -> Option<ServiceOwner> {
    use ServiceOwner as O;
    if !crate::client_game::cgame::is_service_trap(number) {
        return None;
    }
    Some(match number {
        2 | 70 => O::Host,
        3..=6 => O::Cvars,
        10..=13 | 89 => O::Filesystem,
        18..=20 | 22..=27 | 82..=84 | 88 => O::Collision,
        28..=35 | 69 | 80 | 81 => O::Sound,
        36..=48 | 57 | 59 | 73 | 79 | 85..=87 => O::Renderer,
        58 => O::Arena,
        64..=68 => O::PcParser,
        74..=78 => O::Cinematics,
        103..=108 | 111 => O::Math,
        _ => return None,
    })
}

/// Provisional cinematic handles start here, as in the C
/// shim, so a provisional handle never collides with a
/// player handle.
pub const CIN_PROVISIONAL_BASE: i32 = 100;
/// Ring size of the provisional queue, as in the C shim.
pub const CIN_PROVISIONAL_MAX: usize = 64;

/// One renderer cinematic play waiting for the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CinPlayRequest {
    /// Provisional handle handed to the renderer.
    pub handle: i32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub bits: i32,
}

#[derive(Clone, Debug)]
enum CinSlot {
    Empty,
    Pending(CinPlayRequest),
    Resolved(i32),
}

/// The renderer-to-player cinematic queue, direct sharing
/// shape. The renderer side plays, runs, and uploads by
/// provisional handle; the client host flushes pending
/// plays into the player when no Rust frame is live and
/// resolves each provisional handle to the player handle.
/// Semantics mirror the C shim queue exactly, including
/// ring overwrite of the oldest slot.
#[derive(Clone, Debug)]
pub struct CinQueue {
    slots: Vec<CinSlot>,
    next: usize,
}

impl Default for CinQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl CinQueue {
    pub fn new() -> Self {
        Self {
            slots: alloc::vec![CinSlot::Empty; CIN_PROVISIONAL_MAX],
            next: 0,
        }
    }

    fn slot_of(handle: i32) -> Option<usize> {
        let slot = handle.checked_sub(CIN_PROVISIONAL_BASE)?;
        usize::try_from(slot)
            .ok()
            .filter(|slot| *slot < CIN_PROVISIONAL_MAX)
    }

    /// Queue a renderer play and return its provisional
    /// handle. Overwrites the oldest ring slot, as C does.
    pub fn play(&mut self, name: &str, x: i32, y: i32, width: i32, height: i32, bits: i32) -> i32 {
        let slot = self.next % CIN_PROVISIONAL_MAX;
        self.next = self.next.wrapping_add(1);
        let handle = CIN_PROVISIONAL_BASE + slot as i32;
        // Names truncate to MAX_QPATH in the C shim.
        let mut name = String::from(name);
        name.truncate(63);
        self.slots[slot] = CinSlot::Pending(CinPlayRequest {
            handle,
            name,
            x,
            y,
            width,
            height,
            bits,
        });
        handle
    }

    /// Pending plays in slot order, for the host to settle
    /// into the player. Refuses while a Rust frame is live
    /// or a flush is already running, as the C shim does:
    /// a play inside a service trap stays provisional until
    /// settle.
    pub fn flush(&self, frame_depth: u32, flush_busy: bool) -> Vec<CinPlayRequest> {
        if frame_depth > 0 || flush_busy {
            return Vec::new();
        }
        self.slots
            .iter()
            .filter_map(|slot| match slot {
                CinSlot::Pending(request) => Some(request.clone()),
                _ => None,
            })
            .collect()
    }

    /// Record the player handle a provisional play settled
    /// to. Negative means the play failed; run, draw, and
    /// upload then refuse, as C does.
    pub fn resolve(&mut self, handle: i32, player_handle: i32) {
        if let Some(slot) = Self::slot_of(handle) {
            self.slots[slot] = CinSlot::Resolved(player_handle);
        }
    }

    /// Player handle for a provisional or direct handle.
    /// `None` while pending or after a failed play.
    pub fn translate(&self, handle: i32) -> Option<i32> {
        match Self::slot_of(handle) {
            Some(slot) => match self.slots[slot] {
                CinSlot::Resolved(player) if player >= 0 => Some(player),
                _ => None,
            },
            None => (handle >= 0).then_some(handle),
        }
    }

    /// Extents for a pending play update the queued request;
    /// for a resolved handle they settle on the player, so
    /// the caller gets the player handle back.
    pub fn set_extents(
        &mut self,
        handle: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> Option<i32> {
        if let Some(slot) = Self::slot_of(handle)
            && let CinSlot::Pending(request) = &mut self.slots[slot]
        {
            request.x = x;
            request.y = y;
            request.width = width;
            request.height = height;
            return None;
        }
        self.translate(handle)
    }

    /// Close-all drops every pending and resolved mapping.
    pub fn close_all(&mut self) {
        self.slots.fill(CinSlot::Empty);
    }
}

/// One AVI file leg, settled by the host in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AviLeg {
    /// Create the file and write the placeholder header.
    Create { path: String, header: Vec<u8> },
    /// Append one chunk.
    Append { path: String, bytes: Vec<u8> },
    /// Seek to zero and write the finished header.
    RewriteHeader { path: String, header: Vec<u8> },
    /// Close the file.
    Close { path: String },
    /// Console line, wording preserved from `cl_avi.c`.
    Print { line: String },
}

/// Generation-stamped AVI session handle. The command host
/// opens and closes, the renderer host writes video frames,
/// and the sound host writes audio; all three hold this
/// handle, and a stale generation refuses instead of
/// writing into a later session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AviHandle {
    pub generation: u32,
}

/// AVI recording session over `formats::avi::AviWriter`.
/// Rollover closes the current file and opens the suffixed
/// name, dropping the frame that triggered it, as C does.
pub struct AviSession {
    generation: u32,
    open: Option<OpenAvi>,
}

struct OpenAvi {
    path: String,
    config: formats::avi::AviConfig,
    writer: formats::avi::AviWriter,
}

impl Default for AviSession {
    fn default() -> Self {
        Self::new()
    }
}

impl AviSession {
    pub fn new() -> Self {
        Self {
            generation: 0,
            open: None,
        }
    }

    pub fn recording(&self) -> bool {
        self.open.is_some()
    }

    fn live(&self, handle: AviHandle) -> bool {
        handle.generation == self.generation && self.open.is_some()
    }

    /// Open a session. Refuses while one is open or the
    /// frame rate is not positive, as `CL_OpenAVIForWriting`
    /// does; the refusal line rides as a leg.
    pub fn open(
        &mut self,
        path: &str,
        config: formats::avi::AviConfig,
    ) -> Option<(AviHandle, Vec<AviLeg>)> {
        if self.open.is_some() {
            return None;
        }
        let Some((writer, header)) = formats::avi::AviWriter::open(config) else {
            return Some((
                AviHandle {
                    generation: self.generation,
                },
                alloc::vec![AviLeg::Print {
                    line: String::from("^1cl_aviFrameRate must be >= 1\n"),
                }],
            ));
        };
        self.generation = self.generation.wrapping_add(1);
        let path = String::from(path);
        self.open = Some(OpenAvi {
            path: path.clone(),
            config,
            writer,
        });
        Some((
            AviHandle {
                generation: self.generation,
            },
            alloc::vec![AviLeg::Create { path, header }],
        ))
    }

    fn rollover(&mut self) -> Vec<AviLeg> {
        let Some(open) = self.open.take() else {
            return Vec::new();
        };
        let next_path = formats::avi::rollover_name(&open.path);
        let config = open.config;
        let mut legs = finish_legs(open);
        // The reopened session keeps the generation: the
        // hosts holding the handle keep writing, as the C
        // globals did across rollover.
        if let Some((writer, header)) = formats::avi::AviWriter::open(config) {
            self.open = Some(OpenAvi {
                path: next_path.clone(),
                config,
                writer,
            });
            legs.push(AviLeg::Create {
                path: next_path,
                header,
            });
        }
        legs
    }

    /// One renderer video frame. A frame that triggers
    /// rollover is dropped, as C drops it.
    pub fn write_video(&mut self, handle: AviHandle, frame: &[u8]) -> Vec<AviLeg> {
        if !self.live(handle) {
            return Vec::new();
        }
        let open = self.open.as_mut().expect("live session");
        if open.writer.should_rollover(8 + frame.len() as i64 + 2) {
            return self.rollover();
        }
        let bytes = open.writer.write_video_frame(frame);
        alloc::vec![AviLeg::Append {
            path: open.path.clone(),
            bytes,
        }]
    }

    /// One sound PCM submission. Buffered to a frame of
    /// audio by the writer; rollover drops the submission.
    pub fn write_audio(&mut self, handle: AviHandle, pcm: &[u8]) -> Vec<AviLeg> {
        if !self.live(handle) {
            return Vec::new();
        }
        let open = self.open.as_mut().expect("live session");
        if open.writer.should_rollover(8 + pcm.len() as i64 + 2) {
            return self.rollover();
        }
        match open.writer.write_audio_frame(pcm) {
            Some(bytes) => alloc::vec![AviLeg::Append {
                path: open.path.clone(),
                bytes,
            }],
            None => Vec::new(),
        }
    }

    /// Close the session: index append, header rewrite,
    /// close, and the frame-count line, in C order.
    pub fn close(&mut self, handle: AviHandle) -> Vec<AviLeg> {
        if !self.live(handle) {
            return Vec::new();
        }
        let open = self.open.take().expect("live session");
        finish_legs(open)
    }
}

fn finish_legs(open: OpenAvi) -> Vec<AviLeg> {
    let path = open.path.clone();
    let finish = open.writer.finish();
    alloc::vec![
        AviLeg::Append {
            path: path.clone(),
            bytes: finish.index,
        },
        AviLeg::RewriteHeader {
            path: path.clone(),
            header: finish.header,
        },
        AviLeg::Close { path: path.clone() },
        AviLeg::Print {
            line: alloc::format!(
                "Wrote {}:{} frames to {}\n",
                finish.video_frames,
                finish.audio_frames,
                path
            ),
        },
    ]
}

/// Deleting slice for one surviving `q_math.c` or
/// `q_shared.c` symbol in the product link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedOwner {
    /// Deletes with the E4.6 shim internalization: the last
    /// callers are retained and shim C.
    Shim,
    /// Deletes with botlib: botlib C is the last caller.
    Botlib,
    /// Deletes at E4.2: filesystem C is the last caller.
    Files,
    /// Deletes at E4.3: common C is the last caller.
    Common,
    /// Already answered by a Rust subsystem; the C body is
    /// reference for the differential check only.
    RustOwned,
}

/// Surviving product-link symbols from `q_math.c` and
/// `q_shared.c` (linker map audit, 2026-12-25), each with
/// the slice that deletes it. This is the named deleting
/// slice the E4 ledger flag 9 asked for: attrition is not
/// assumed, every symbol names its last caller group.
pub const SHARED_SURVIVORS: &[(&str, SharedOwner)] = &[
    ("AngleVectors", SharedOwner::Botlib),
    ("AxisClear", SharedOwner::Shim),
    ("COM_CompareExtension", SharedOwner::Files),
    ("COM_DefaultExtension", SharedOwner::Files),
    ("COM_GetExtension", SharedOwner::Files),
    ("COM_Parse", SharedOwner::RustOwned),
    ("COM_StripExtension", SharedOwner::Files),
    ("Com_Clamp", SharedOwner::Shim),
    ("Com_HexStrToInt", SharedOwner::Shim),
    ("Com_SkipCharset", SharedOwner::RustOwned),
    ("Com_SkipTokens", SharedOwner::RustOwned),
    ("Com_TruncateLongString", SharedOwner::Common),
    ("Com_sprintf", SharedOwner::Common),
    ("Info_NextPair", SharedOwner::RustOwned),
    ("Info_ValueForKey", SharedOwner::RustOwned),
    ("Q_CleanStr", SharedOwner::Shim),
    ("Q_CountChar", SharedOwner::Shim),
    ("Q_IsColorString", SharedOwner::Shim),
    ("Q_acos", SharedOwner::Shim),
    ("Q_isanumber", SharedOwner::Common),
    ("Q_isintegral", SharedOwner::Shim),
    ("Q_strcat", SharedOwner::Shim),
    ("Q_stricmp", SharedOwner::Shim),
    ("Q_stricmpn", SharedOwner::Shim),
    ("Q_strlwr", SharedOwner::Shim),
    ("Q_strncmp", SharedOwner::Shim),
    ("Q_strncpyz", SharedOwner::Shim),
    ("ShortSwap", SharedOwner::Files),
    ("VectorNormalize", SharedOwner::Botlib),
    ("VectorNormalize2", SharedOwner::Botlib),
    ("va", SharedOwner::Common),
    ("vectoangles", SharedOwner::Botlib),
    ("g_color_table", SharedOwner::Shim),
    ("vec3_origin", SharedOwner::Shim),
];

/// Pure `q_math.c` and `q_shared.c` values beside the C
/// bodies. Behavior is the C spec, quirks included; the
/// deletion slice swaps callers onto these or onto the
/// subsystem that already owns the same value.
pub mod shared {
    use alloc::{string::String, vec::Vec};

    /// `Q_IsColorString`: caret plus a digit, not `^^`.
    pub fn is_color_string(text: &[u8]) -> bool {
        text.len() >= 2 && text[0] == b'^' && text[1] != b'^' && text[1].is_ascii_digit()
    }

    /// `Com_Clamp`.
    pub fn clamp(min: f32, max: f32, value: f32) -> f32 {
        if value < min {
            min
        } else if value > max {
            max
        } else {
            value
        }
    }

    /// `COM_GetExtension`: text after the last dot in the
    /// last path component, empty when there is none.
    pub fn extension(name: &[u8]) -> &[u8] {
        let mut at = name.len();
        while at > 0 {
            at -= 1;
            if name[at] == b'.' {
                return &name[at + 1..];
            }
            if name[at] == b'/' {
                break;
            }
        }
        &[]
    }

    /// `COM_StripExtension` into a fixed destination.
    pub fn strip_extension(name: &[u8], dest_size: usize) -> Vec<u8> {
        let ext = extension(name);
        let keep = if ext.is_empty() {
            name.len()
        } else {
            name.len() - ext.len() - 1
        };
        let mut out = name[..keep].to_vec();
        out.truncate(dest_size.saturating_sub(1));
        out
    }

    /// `COM_CompareExtension`: case-insensitive, and the
    /// extension argument carries its dot.
    pub fn compare_extension(name: &[u8], ext: &[u8]) -> bool {
        // C compares the name suffix with the whole
        // extension argument, dot included when present.
        ext.len() <= name.len() && name[name.len() - ext.len()..].eq_ignore_ascii_case(ext)
    }

    /// `COM_DefaultExtension`: append when the name has no
    /// extension in its last component.
    pub fn default_extension(name: &[u8], ext: &[u8], max_size: usize) -> Vec<u8> {
        let mut out = name.to_vec();
        if extension(name).is_empty() {
            out.extend_from_slice(ext);
        }
        out.truncate(max_size.saturating_sub(1));
        out
    }

    /// `Q_strncpyz` destination image: copy, always
    /// terminated, cut to fit.
    pub fn strncpyz(src: &[u8], dest_size: usize) -> Vec<u8> {
        let mut out = src.to_vec();
        out.truncate(dest_size.saturating_sub(1));
        out
    }

    /// `Q_stricmp` sign, ASCII case folding as C does.
    pub fn stricmp(a: &[u8], b: &[u8]) -> i32 {
        stricmpn(a, b, usize::MAX)
    }

    /// `Q_stricmpn` sign over at most `n` bytes.
    pub fn stricmpn(a: &[u8], b: &[u8], n: usize) -> i32 {
        for i in 0..n {
            let (x, y) = (
                a.get(i).copied().unwrap_or(0),
                b.get(i).copied().unwrap_or(0),
            );
            let (x, y) = (x.to_ascii_lowercase(), y.to_ascii_lowercase());
            if x != y {
                return i32::from(x) - i32::from(y);
            }
            if x == 0 {
                return 0;
            }
        }
        0
    }

    /// `Q_strncmp` sign over at most `n` bytes.
    pub fn strncmp(a: &[u8], b: &[u8], n: usize) -> i32 {
        for i in 0..n {
            let (x, y) = (
                a.get(i).copied().unwrap_or(0),
                b.get(i).copied().unwrap_or(0),
            );
            if x != y {
                return i32::from(x) - i32::from(y);
            }
            if x == 0 {
                return 0;
            }
        }
        0
    }

    /// `Q_strlwr` / `Q_strupr` images.
    pub fn strlwr(text: &[u8]) -> Vec<u8> {
        text.iter().map(u8::to_ascii_lowercase).collect()
    }
    pub fn strupr(text: &[u8]) -> Vec<u8> {
        text.iter().map(u8::to_ascii_uppercase).collect()
    }

    /// `Q_strcat` destination image.
    pub fn strcat(dest: &[u8], src: &[u8], size: usize) -> Vec<u8> {
        let mut out = dest.to_vec();
        out.extend_from_slice(src);
        out.truncate(size.saturating_sub(1));
        out
    }

    /// `Q_CleanStr`: strip color codes and non-printables.
    pub fn clean_str(text: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            if is_color_string(&text[i..]) {
                i += 2;
                continue;
            }
            if (0x20..0x7f).contains(&text[i]) {
                out.push(text[i]);
            }
            i += 1;
        }
        out
    }

    /// `Q_CountChar`.
    pub fn count_char(text: &[u8], needle: u8) -> i32 {
        text.iter().filter(|byte| **byte == needle).count() as i32
    }

    /// `Com_HexStrToInt`: `0x` prefix required, -1 on any
    /// non-hex digit, as C.
    pub fn hex_str_to_int(text: &[u8]) -> i32 {
        if text.len() < 3 || &text[..2] != b"0x" {
            return -1;
        }
        let mut value: i32 = 0;
        for byte in &text[2..] {
            let digit = match byte {
                b'0'..=b'9' => i32::from(byte - b'0'),
                b'a'..=b'f' => i32::from(byte - b'a') + 10,
                b'A'..=b'F' => i32::from(byte - b'A') + 10,
                _ => return -1,
            };
            value = value.wrapping_mul(16).wrapping_add(digit);
        }
        value
    }

    /// `Q_isanumber`: C defers to `strtod` consuming the
    /// whole string, so exponent forms count and a bare
    /// sign or dot does not.
    pub fn is_a_number(text: &[u8]) -> bool {
        let mut i = 0;
        while i < text.len() && text[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < text.len() && (text[i] == b'-' || text[i] == b'+') {
            i += 1;
        }
        let mut digits = false;
        while i < text.len() && text[i].is_ascii_digit() {
            digits = true;
            i += 1;
        }
        if i < text.len() && text[i] == b'.' {
            i += 1;
            while i < text.len() && text[i].is_ascii_digit() {
                digits = true;
                i += 1;
            }
        }
        if !digits {
            return false;
        }
        if i < text.len() && (text[i] == b'e' || text[i] == b'E') {
            i += 1;
            if i < text.len() && (text[i] == b'-' || text[i] == b'+') {
                i += 1;
            }
            let mut exponent_digits = false;
            while i < text.len() && text[i].is_ascii_digit() {
                exponent_digits = true;
                i += 1;
            }
            if !exponent_digits {
                return false;
            }
        }
        i == text.len()
    }

    /// `Q_isintegral`.
    pub fn is_integral(value: f32) -> bool {
        value == floor_f32(value)
    }

    /// `Com_TruncateLongString`: middle elision in the
    /// 64-byte `TRUNCATE_LENGTH` buffer shape.
    pub fn truncate_long_string(text: &[u8]) -> Vec<u8> {
        const CAP: usize = 64;
        if text.len() <= CAP {
            return strncpyz(text, CAP);
        }
        let mut out = strncpyz(text, CAP / 2 - 3);
        out = strcat(&out, b" ... ", CAP);
        strcat(&out, &text[text.len() - CAP / 2 + 3..], CAP)
    }

    pub fn floor_f32(value: f32) -> f32 {
        let whole = value as i64;
        if value < 0.0 && value != whole as f32 {
            (whole - 1) as f32
        } else {
            whole as f32
        }
    }

    fn sqrt_f64(value: f64) -> f64 {
        if value <= 0.0 || value.is_nan() {
            return value;
        }
        let mut guess = f64::from_bits((value.to_bits() >> 1) + (1023 << 51));
        for _ in 0..6 {
            guess = 0.5 * (guess + value / guess);
        }
        guess
    }

    /// `VectorNormalize`: returns length, scales in place
    /// shape as a value pair. Zero vector stays zero.
    pub fn vector_normalize(vector: [f32; 3]) -> ([f32; 3], f32) {
        let length = sqrt_f64(
            f64::from(vector[0]) * f64::from(vector[0])
                + f64::from(vector[1]) * f64::from(vector[1])
                + f64::from(vector[2]) * f64::from(vector[2]),
        ) as f32;
        if length == 0.0 {
            return (vector, 0.0);
        }
        let scale = 1.0 / length;
        (
            [vector[0] * scale, vector[1] * scale, vector[2] * scale],
            length,
        )
    }

    /// `AxisClear`.
    pub fn axis_clear() -> [[f32; 3]; 3] {
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    }

    /// Sine in f64, range-reduced Taylor form. Beside
    /// value: guest trap math still settles through
    /// platform facts for libm bit exactness.
    pub fn sin_f64(x: f64) -> f64 {
        const TWO_PI: f64 = core::f64::consts::TAU;
        const HALF_PI: f64 = core::f64::consts::FRAC_PI_2;
        const PI: f64 = core::f64::consts::PI;
        let k = if x >= 0.0 {
            ((x + PI) / TWO_PI) as i64
        } else {
            ((x - PI) / TWO_PI) as i64
        };
        let mut r = x - k as f64 * TWO_PI;
        if r > HALF_PI {
            r = PI - r;
        } else if r < -HALF_PI {
            r = -PI - r;
        }
        let r2 = r * r;
        let mut term = r;
        let mut sum = r;
        for coeff in [
            -1.0 / 6.0,
            1.0 / 120.0,
            -1.0 / 5040.0,
            1.0 / 362_880.0,
            -1.0 / 39_916_800.0,
            1.0 / 6_227_020_800.0,
        ] {
            term *= r2;
            sum += term * coeff;
        }
        sum
    }

    pub fn cos_f64(x: f64) -> f64 {
        sin_f64(x + core::f64::consts::FRAC_PI_2)
    }

    /// `AngleVectors` forward, right, up for pitch, yaw,
    /// roll in degrees.
    pub fn angle_vectors(angles: [f32; 3]) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let to_rad = core::f64::consts::PI / 180.0;
        let (sp, cp) = (
            sin_f64(f64::from(angles[0]) * to_rad),
            cos_f64(f64::from(angles[0]) * to_rad),
        );
        let (sy, cy) = (
            sin_f64(f64::from(angles[1]) * to_rad),
            cos_f64(f64::from(angles[1]) * to_rad),
        );
        let (sr, cr) = (
            sin_f64(f64::from(angles[2]) * to_rad),
            cos_f64(f64::from(angles[2]) * to_rad),
        );
        let forward = [cp * cy, cp * sy, -sp];
        let right = [
            -sr * sp * cy + -cr * -sy,
            -sr * sp * sy + -cr * cy,
            -sr * cp,
        ];
        let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
        let cast = |v: [f64; 3]| [v[0] as f32, v[1] as f32, v[2] as f32];
        (cast(forward), cast(right), cast(up))
    }

    /// `Q_acos`: clamp to [-1, 1] first, as C does.
    pub fn q_acos(value: f32) -> f32 {
        let value = clamp(-1.0, 1.0, value);
        // acos(x) = atan2(sqrt(1-x*x), x); atan via the
        // half-angle reduction to a Taylor series.
        let y = sqrt_f64(1.0 - f64::from(value) * f64::from(value));
        atan2_f64(y, f64::from(value)) as f32
    }

    pub fn atan2_f64(y: f64, x: f64) -> f64 {
        if x > 0.0 {
            atan_f64(y / x)
        } else if x < 0.0 {
            if y >= 0.0 {
                atan_f64(y / x) + core::f64::consts::PI
            } else {
                atan_f64(y / x) - core::f64::consts::PI
            }
        } else if y > 0.0 {
            core::f64::consts::FRAC_PI_2
        } else if y < 0.0 {
            -core::f64::consts::FRAC_PI_2
        } else {
            0.0
        }
    }

    fn atan_f64(mut x: f64) -> f64 {
        // Reduce by tan half-angle: atan(x) = 2 atan(x /
        // (1 + sqrt(1 + x*x))), three times, then Taylor.
        let mut scale = 1.0;
        for _ in 0..3 {
            x = x / (1.0 + sqrt_f64(1.0 + x * x));
            scale *= 2.0;
        }
        let x2 = x * x;
        let mut term = x;
        let mut sum = x;
        for (i, coeff) in [1.0 / 3.0, 1.0 / 5.0, 1.0 / 7.0, 1.0 / 9.0, 1.0 / 11.0]
            .iter()
            .enumerate()
        {
            term *= x2;
            if i % 2 == 0 {
                sum -= term * coeff;
            } else {
                sum += term * coeff;
            }
        }
        sum * scale
    }

    /// `vectoangles` pitch and yaw in degrees, roll zero.
    pub fn vector_to_angles(vector: [f32; 3]) -> [f32; 3] {
        if vector[1] == 0.0 && vector[0] == 0.0 {
            let pitch = if vector[2] > 0.0 { 90.0 } else { 270.0 };
            return [-pitch, 0.0, 0.0];
        }
        let mut yaw = (atan2_f64(f64::from(vector[1]), f64::from(vector[0])) * 180.0
            / core::f64::consts::PI) as f32;
        if yaw < 0.0 {
            yaw += 360.0;
        }
        let forward = sqrt_f64(
            f64::from(vector[0]) * f64::from(vector[0])
                + f64::from(vector[1]) * f64::from(vector[1]),
        );
        let mut pitch =
            (atan2_f64(f64::from(vector[2]), forward) * 180.0 / core::f64::consts::PI) as f32;
        if pitch < 0.0 {
            pitch += 360.0;
        }
        [-pitch, yaw, 0.0]
    }

    /// `ShortSwap` image.
    pub fn short_swap(value: i16) -> i16 {
        value.swap_bytes()
    }

    /// Name kept for the inventory test.
    pub fn survivor_names() -> Vec<String> {
        super::SHARED_SURVIVORS
            .iter()
            .map(|(name, _)| String::from(*name))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "legacy-qvm")]
    #[test]
    fn ui_service_owners_cover_every_service_trap() {
        for number in -1..=120 {
            let service = matches!(classify_ui_trap(number), Some((_, UiTrapRoute::Service)));
            assert_eq!(
                service,
                ui_service_owner(number).is_some(),
                "ui trap {number}"
            );
        }
        // Key and argv traps left the retained handler.
        for number in [10, 11, 34, 35, 36, 39] {
            assert_eq!(ui_service_owner(number), None, "ui trap {number}");
        }
    }

    #[cfg(feature = "legacy-qvm")]
    #[test]
    fn cgame_service_owners_cover_every_service_trap() {
        for number in -1..=120 {
            assert_eq!(
                crate::client_game::cgame::is_service_trap(number),
                cgame_service_owner(number).is_some(),
                "cgame trap {number}"
            );
        }
        for number in [60, 61, 63] {
            assert_eq!(cgame_service_owner(number), None, "cgame trap {number}");
        }
    }

    #[test]
    fn cin_queue_provisional_lifecycle() {
        let mut queue = CinQueue::new();
        let handle = queue.play("video/intro.roq", 0, 0, 256, 256, 7);
        assert_eq!(handle, CIN_PROVISIONAL_BASE);
        assert_eq!(queue.translate(handle), None);
        // Refuses under a live Rust frame.
        assert!(queue.flush(1, false).is_empty());
        assert!(queue.flush(0, true).is_empty());
        // Extents update the pending request.
        assert_eq!(queue.set_extents(handle, 1, 2, 3, 4), None);
        let pending = queue.flush(0, false);
        assert_eq!(pending.len(), 1);
        assert_eq!((pending[0].x, pending[0].width), (1, 3));
        queue.resolve(handle, 5);
        assert_eq!(queue.translate(handle), Some(5));
        assert_eq!(queue.set_extents(handle, 0, 0, 9, 9), Some(5));
        // Failed play refuses.
        let failed = queue.play("missing.roq", 0, 0, 1, 1, 0);
        queue.resolve(failed, -1);
        assert_eq!(queue.translate(failed), None);
        // Direct handles pass through; negative refuse.
        assert_eq!(queue.translate(3), Some(3));
        assert_eq!(queue.translate(-1), None);
        queue.close_all();
        assert_eq!(queue.translate(handle), None);
    }

    #[test]
    fn cin_queue_ring_overwrites_oldest() {
        let mut queue = CinQueue::new();
        let first = queue.play("a.roq", 0, 0, 1, 1, 0);
        for _ in 0..CIN_PROVISIONAL_MAX {
            queue.play("b.roq", 0, 0, 1, 1, 0);
        }
        // The first slot now holds the newest play.
        let pending = queue.flush(0, false);
        assert_eq!(pending.len(), CIN_PROVISIONAL_MAX);
        assert!(pending.iter().all(|request| request.name == "b.roq"));
        assert_eq!(first, CIN_PROVISIONAL_BASE);
    }

    fn avi_config() -> formats::avi::AviConfig {
        formats::avi::AviConfig {
            frame_rate: 25,
            width: 64,
            height: 48,
            motion_jpeg: true,
            audio: Some(formats::avi::AviAudio {
                rate: 44100,
                channels: 2,
                bits: 16,
            }),
        }
    }

    #[test]
    fn avi_session_legs_in_order_and_stale_handle_refuses() {
        let mut session = AviSession::new();
        let (handle, legs) = session.open("videos/demo.avi", avi_config()).unwrap();
        assert!(matches!(legs[0], AviLeg::Create { .. }));
        assert!(session.recording());
        // Second open refuses while recording.
        assert!(session.open("videos/other.avi", avi_config()).is_none());
        let legs = session.write_video(handle, &[1, 2, 3]);
        assert!(matches!(legs[0], AviLeg::Append { .. }));
        // Audio buffers below one frame: no leg yet.
        assert!(session.write_audio(handle, &[0u8; 100]).is_empty());
        let legs = session.write_audio(handle, &[0u8; 8000]);
        assert!(matches!(legs[0], AviLeg::Append { .. }));
        let legs = session.close(handle);
        assert_eq!(legs.len(), 4);
        assert!(matches!(legs[1], AviLeg::RewriteHeader { .. }));
        assert!(matches!(legs[3], AviLeg::Print { .. }));
        assert!(!session.recording());
        // Stale handle writes nothing into a later session.
        let (next, _) = session.open("videos/next.avi", avi_config()).unwrap();
        assert_ne!(handle, next);
        assert!(session.write_video(handle, &[9]).is_empty());
        assert!(session.close(handle).is_empty());
        assert!(session.recording());
    }

    #[test]
    fn avi_session_bad_frame_rate_prints_refusal() {
        let mut session = AviSession::new();
        let mut config = avi_config();
        config.frame_rate = 0;
        let (_, legs) = session.open("videos/demo.avi", config).unwrap();
        assert!(matches!(legs[0], AviLeg::Print { .. }));
        assert!(!session.recording());
    }

    #[test]
    fn avi_seeded_session_matches_writer_and_drops_audio_residue() {
        // Seeded comparison for the flip residue decision:
        // session legs assembled as a file equal the direct
        // AviWriter bytes for the same deterministic input,
        // and leftover PCM below one frame at close is
        // dropped, not carried into the next session (the
        // C static buffer carried it; per-session buffering
        // is the decided shape).
        let assemble = |legs: Vec<AviLeg>, file: &mut Vec<u8>| {
            for leg in legs {
                match leg {
                    AviLeg::Create { header, .. } => *file = header,
                    AviLeg::Append { bytes, .. } => file.extend_from_slice(&bytes),
                    AviLeg::RewriteHeader { header, .. } => {
                        file[..header.len()].copy_from_slice(&header)
                    }
                    AviLeg::Close { .. } | AviLeg::Print { .. } => {}
                }
            }
        };
        let mut seed = 1337u32;
        let mut byte = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        };
        let mut session = AviSession::new();
        let (handle, legs) = session.open("videos/seeded.avi", avi_config()).unwrap();
        let mut file = Vec::new();
        assemble(legs, &mut file);
        let (mut writer, header) = formats::avi::AviWriter::open(avi_config()).unwrap();
        let mut direct = header;
        for _ in 0..30 {
            let frame: Vec<u8> = (0..500).map(|_| byte()).collect();
            assemble(session.write_video(handle, &frame), &mut file);
            direct.extend_from_slice(&writer.write_video_frame(&frame));
            let pcm: Vec<u8> = (0..2940).map(|_| byte()).collect();
            assemble(session.write_audio(handle, &pcm), &mut file);
            if let Some(bytes) = writer.write_audio_frame(&pcm) {
                direct.extend_from_slice(&bytes);
            }
        }
        // Residue below one audio frame, then close.
        let residue = [7u8; 100];
        assert!(session.write_audio(handle, &residue).is_empty());
        let _ = writer.write_audio_frame(&residue);
        assemble(session.close(handle), &mut file);
        let finish = writer.finish();
        direct.extend_from_slice(&finish.index);
        direct[..finish.header.len()].copy_from_slice(&finish.header);
        assert_eq!(file, direct);
        // Next session starts clean: residue does not
        // complete its first audio frame early.
        let (next, _) = session.open("videos/next.avi", avi_config()).unwrap();
        assert!(session.write_audio(next, &[0u8; 100]).is_empty());
        let _ = session.close(next);
    }

    #[test]
    fn shared_survivors_name_deleting_slices() {
        assert_eq!(SHARED_SURVIVORS.len(), 34);
        let names = shared::survivor_names();
        for name in ["AngleVectors", "Q_strncpyz", "va", "Info_ValueForKey"] {
            assert!(names.iter().any(|n| n == name), "{name}");
        }
        // No duplicate symbols.
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn shared_values_match_c_shapes() {
        assert!(shared::is_color_string(b"^1red"));
        assert!(!shared::is_color_string(b"^^red"));
        assert_eq!(shared::extension(b"maps/aggressor.bsp"), b"bsp");
        assert_eq!(shared::extension(b"maps.d/aggressor"), b"");
        assert_eq!(shared::strip_extension(b"a/b.txt", 64), b"a/b");
        assert!(shared::compare_extension(b"a/B.TXT", b".txt"));
        assert_eq!(shared::default_extension(b"a/b", b".txt", 64), b"a/b.txt");
        assert_eq!(shared::strncpyz(b"abcdef", 4), b"abc");
        assert!(shared::stricmp(b"AbC", b"aBd") < 0);
        assert_eq!(shared::stricmpn(b"abc", b"abd", 2), 0);
        assert_eq!(shared::clean_str(b"^1hi\x01 there"), b"hi there");
        assert_eq!(shared::count_char(b"a/b/c", b'/'), 2);
        assert_eq!(shared::hex_str_to_int(b"0x1f"), 31);
        assert_eq!(shared::hex_str_to_int(b"1f"), -1);
        assert!(shared::is_a_number(b"-12.5"));
        assert!(!shared::is_a_number(b"12a"));
        assert!(shared::is_integral(3.0));
        assert!(!shared::is_integral(3.5));
        let (unit, length) = shared::vector_normalize([3.0, 0.0, 4.0]);
        assert!((length - 5.0).abs() < 1e-6);
        assert!((unit[0] - 0.6).abs() < 1e-6);
        assert_eq!(shared::axis_clear()[1], [0.0, 1.0, 0.0]);
        let (forward, _, _) = shared::angle_vectors([0.0, 90.0, 0.0]);
        assert!(forward[0].abs() < 1e-6 && (forward[1] - 1.0).abs() < 1e-6);
        assert!((shared::q_acos(1.0)).abs() < 1e-6);
        assert!((shared::q_acos(2.0)).abs() < 1e-6);
        assert!((shared::q_acos(0.0) - core::f32::consts::FRAC_PI_2).abs() < 1e-6);
        let angles = shared::vector_to_angles([0.0, 1.0, 0.0]);
        assert!((angles[1] - 90.0).abs() < 1e-4);
        assert_eq!(shared::vector_to_angles([0.0, 0.0, 1.0])[0], -90.0);
        assert_eq!(shared::short_swap(0x0102), 0x0201);
    }
}
