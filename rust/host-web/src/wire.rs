//! Binary wire encoding for FrameInput and HostRequest
//! across the JS boundary (composition slice).
//!
//! Until now the raw module boundary carried only the key
//! queue and step counts. This codec carries the whole
//! contract: every HostEvent, controller snapshot, storage
//! completion and progress report, and random completion
//! inbound; every HostRequest outbound. Format is
//! little-endian, tag-prefixed, length-prefixed strings
//! and bytes, magic plus version checked, trailing bytes
//! refused. `web/host.js` mirrors it exactly
//! (`encodeFrameInput`, `decodeHostRequests`); Node tests
//! round-trip through the wasm exports, so drift fails.
//!
//! Tags are append-only: a new variant takes the next tag,
//! never renumbers. Unknown tags are decode errors, not
//! skipped, because silently dropping a host event is how
//! input sticks.

use alloc::string::String;
use alloc::vec::Vec;

use crate::contract::*;

pub const WIRE_MAGIC: &[u8; 4] = b"IDT3";
pub const WIRE_VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    BadMagic,
    BadVersion,
    Truncated,
    UnknownTag(u8),
    BadUtf8,
    Trailing,
    TooLarge,
}

struct Writer {
    buf: Vec<u8>,
}
impl Writer {
    fn new() -> Self {
        let mut buf = Vec::new();
        buf.extend_from_slice(WIRE_MAGIC);
        buf.push(WIRE_VERSION);
        Self { buf }
    }
    fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    fn bool(&mut self, v: bool) {
        self.u8(u8::from(v));
    }
    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }
    fn bytes(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.buf.extend_from_slice(v);
    }
    fn text(&mut self, v: &str) {
        self.bytes(v.as_bytes());
    }
    fn count(&mut self, n: usize) {
        self.u32(n as u32);
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Result<Self, WireError> {
        if buf.len() < 5 {
            return Err(WireError::Truncated);
        }
        if &buf[..4] != WIRE_MAGIC {
            return Err(WireError::BadMagic);
        }
        if buf[4] != WIRE_VERSION {
            return Err(WireError::BadVersion);
        }
        Ok(Self { buf, at: 5 })
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.at + n > self.buf.len() {
            return Err(WireError::Truncated);
        }
        let out = &self.buf[self.at..self.at + n];
        self.at += n;
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> Result<bool, WireError> {
        Ok(self.u8()? != 0)
    }
    fn u16(&mut self) -> Result<u16, WireError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i16(&mut self) -> Result<i16, WireError> {
        Ok(i16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, WireError> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, WireError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> Result<Vec<u8>, WireError> {
        let len = self.u32()? as usize;
        if len > 256 * 1024 * 1024 {
            return Err(WireError::TooLarge);
        }
        Ok(self.take(len)?.to_vec())
    }
    fn text(&mut self) -> Result<String, WireError> {
        String::from_utf8(self.bytes()?).map_err(|_| WireError::BadUtf8)
    }
    fn count(&mut self) -> Result<usize, WireError> {
        let n = self.u32()? as usize;
        if n > 1_000_000 {
            return Err(WireError::TooLarge);
        }
        Ok(n)
    }
    fn finish(self) -> Result<(), WireError> {
        if self.at == self.buf.len() {
            Ok(())
        } else {
            Err(WireError::Trailing)
        }
    }
}

fn outcome_tag(o: RequestOutcome) -> u8 {
    match o {
        RequestOutcome::Granted => 0,
        RequestOutcome::Denied => 1,
        RequestOutcome::RevokedByUser => 2,
        RequestOutcome::Unsupported => 3,
    }
}
fn outcome(r: &mut Reader) -> Result<RequestOutcome, WireError> {
    Ok(match r.u8()? {
        0 => RequestOutcome::Granted,
        1 => RequestOutcome::Denied,
        2 => RequestOutcome::RevokedByUser,
        3 => RequestOutcome::Unsupported,
        t => return Err(WireError::UnknownTag(t)),
    })
}

fn write_canvas(w: &mut Writer, c: &CanvasSize) {
    w.u32(c.width);
    w.u32(c.height);
    w.u32(c.scale_milli);
}
fn read_canvas(r: &mut Reader) -> Result<CanvasSize, WireError> {
    Ok(CanvasSize {
        width: r.u32()?,
        height: r.u32()?,
        scale_milli: r.u32()?,
    })
}

fn write_event(w: &mut Writer, event: &HostEvent) {
    match event {
        HostEvent::Resize(c) => {
            w.u8(0);
            write_canvas(w, c);
        }
        HostEvent::Focus { focused } => {
            w.u8(1);
            w.bool(*focused);
        }
        HostEvent::Visibility { visible } => {
            w.u8(2);
            w.bool(*visible);
        }
        HostEvent::Key(k) => {
            w.u8(3);
            w.u16(k.key);
            w.bool(k.down);
            w.bool(k.repeat);
            w.u32(k.time_ms);
        }
        HostEvent::Text { text, time_ms } => {
            w.u8(4);
            w.text(text);
            w.u32(*time_ms);
        }
        HostEvent::MouseMotion { dx, dy, time_ms } => {
            w.u8(5);
            w.i32(*dx);
            w.i32(*dy);
            w.u32(*time_ms);
        }
        HostEvent::PointerAt { x, y, time_ms } => {
            w.u8(27);
            w.i32(*x);
            w.i32(*y);
            w.u32(*time_ms);
        }
        HostEvent::MouseButton {
            button,
            down,
            time_ms,
        } => {
            w.u8(6);
            w.u8(*button);
            w.bool(*down);
            w.u32(*time_ms);
        }
        HostEvent::Wheel { dx, dy, time_ms } => {
            w.u8(7);
            w.i32(*dx);
            w.i32(*dy);
            w.u32(*time_ms);
        }
        HostEvent::ControllerConnected { id } => {
            w.u8(8);
            w.u32(*id);
        }
        HostEvent::ControllerDisconnected { id } => {
            w.u8(9);
            w.u32(*id);
        }
        HostEvent::DropFile { name, bytes } => {
            w.u8(10);
            w.text(name);
            w.bytes(bytes);
        }
        HostEvent::Paste { text } => {
            w.u8(11);
            w.text(text);
        }
        HostEvent::ClipboardRead { id, result } => {
            w.u8(12);
            w.u64(*id);
            match result {
                Ok(text) => {
                    w.u8(0);
                    w.text(text);
                }
                Err(e) => {
                    w.u8(1 + match e {
                        ClipboardError::Denied => 0,
                        ClipboardError::Unsupported => 1,
                        ClipboardError::Empty => 2,
                    });
                }
            }
        }
        HostEvent::DropRejected {
            name,
            size_bytes,
            reason,
        } => {
            w.u8(13);
            w.text(name);
            w.u64(*size_bytes);
            w.u8(match reason {
                DropRejectReason::TooLarge => 0,
                DropRejectReason::Directory => 1,
                DropRejectReason::Unreadable => 2,
            });
        }
        HostEvent::TextComposition { text, cursor } => {
            w.u8(14);
            w.text(text);
            w.u32(*cursor);
        }
        HostEvent::PointerLockChanged { locked, outcome: o } => {
            w.u8(15);
            w.bool(*locked);
            w.u8(outcome_tag(*o));
        }
        HostEvent::FullscreenChanged {
            fullscreen,
            outcome: o,
        } => {
            w.u8(16);
            w.bool(*fullscreen);
            w.u8(outcome_tag(*o));
        }
        HostEvent::GlContextCreated {
            capabilities,
            canvas,
        } => {
            w.u8(17);
            w.u8(capabilities.version_major);
            w.u8(capabilities.version_minor);
            w.u32(capabilities.max_texture_size);
            w.u32(capabilities.max_texture_units);
            w.bool(capabilities.anisotropic_filtering);
            w.bool(capabilities.float_color_buffer);
            w.bool(capabilities.depth_texture);
            w.count(capabilities.extensions.len());
            for ext in &capabilities.extensions {
                w.text(ext);
            }
            write_canvas(w, canvas);
        }
        HostEvent::GlContextLost => w.u8(18),
        HostEvent::AudioOutputOpened { config, latency_ms } => {
            w.u8(19);
            w.u32(config.sample_rate);
            w.u8(config.channels);
            w.u32(*latency_ms);
        }
        HostEvent::AudioOutputUnderrun { frames_missing } => {
            w.u8(20);
            w.u32(*frames_missing);
        }
        HostEvent::AudioOutputClosed { outcome: o } => {
            w.u8(21);
            w.u8(outcome_tag(*o));
        }
        HostEvent::AudioCaptureStarted {
            sample_rate,
            channels,
        } => {
            w.u8(22);
            w.u32(*sample_rate);
            w.u8(*channels);
        }
        HostEvent::AudioCaptureFrames {
            samples,
            sample_rate,
            channels,
            time_ms,
        } => {
            w.u8(23);
            w.count(samples.len());
            for s in samples {
                w.i16(*s);
            }
            w.u32(*sample_rate);
            w.u8(*channels);
            w.u32(*time_ms);
        }
        HostEvent::AudioCaptureEnded { outcome: o } => {
            w.u8(24);
            w.u8(outcome_tag(*o));
        }
        HostEvent::StoragePersistence {
            persistent,
            usage_bytes,
            quota_bytes,
        } => {
            w.u8(25);
            w.bool(*persistent);
            w.u64(*usage_bytes);
            match quota_bytes {
                Some(q) => {
                    w.bool(true);
                    w.u64(*q);
                }
                None => w.bool(false),
            }
        }
        HostEvent::EndpointStateChanged {
            endpoint,
            display,
            state,
        } => {
            w.u8(26);
            w.u64(*endpoint);
            w.text(display);
            w.u8(match state {
                EndpointState::Connecting => 0,
                EndpointState::Open => 1,
                EndpointState::Closed => 2,
                EndpointState::Failed => 3,
            });
        }
    }
}

fn read_event(r: &mut Reader) -> Result<HostEvent, WireError> {
    Ok(match r.u8()? {
        0 => HostEvent::Resize(read_canvas(r)?),
        1 => HostEvent::Focus { focused: r.bool()? },
        2 => HostEvent::Visibility { visible: r.bool()? },
        3 => HostEvent::Key(KeyEvent {
            key: r.u16()?,
            down: r.bool()?,
            repeat: r.bool()?,
            time_ms: r.u32()?,
        }),
        4 => HostEvent::Text {
            text: r.text()?,
            time_ms: r.u32()?,
        },
        5 => HostEvent::MouseMotion {
            dx: r.i32()?,
            dy: r.i32()?,
            time_ms: r.u32()?,
        },
        27 => HostEvent::PointerAt {
            x: r.i32()?,
            y: r.i32()?,
            time_ms: r.u32()?,
        },
        6 => HostEvent::MouseButton {
            button: r.u8()?,
            down: r.bool()?,
            time_ms: r.u32()?,
        },
        7 => HostEvent::Wheel {
            dx: r.i32()?,
            dy: r.i32()?,
            time_ms: r.u32()?,
        },
        8 => HostEvent::ControllerConnected { id: r.u32()? },
        9 => HostEvent::ControllerDisconnected { id: r.u32()? },
        10 => HostEvent::DropFile {
            name: r.text()?,
            bytes: r.bytes()?,
        },
        11 => HostEvent::Paste { text: r.text()? },
        12 => {
            let id = r.u64()?;
            let result = match r.u8()? {
                0 => Ok(r.text()?),
                1 => Err(ClipboardError::Denied),
                2 => Err(ClipboardError::Unsupported),
                3 => Err(ClipboardError::Empty),
                t => return Err(WireError::UnknownTag(t)),
            };
            HostEvent::ClipboardRead { id, result }
        }
        13 => HostEvent::DropRejected {
            name: r.text()?,
            size_bytes: r.u64()?,
            reason: match r.u8()? {
                0 => DropRejectReason::TooLarge,
                1 => DropRejectReason::Directory,
                2 => DropRejectReason::Unreadable,
                t => return Err(WireError::UnknownTag(t)),
            },
        },
        14 => HostEvent::TextComposition {
            text: r.text()?,
            cursor: r.u32()?,
        },
        15 => HostEvent::PointerLockChanged {
            locked: r.bool()?,
            outcome: outcome(r)?,
        },
        16 => HostEvent::FullscreenChanged {
            fullscreen: r.bool()?,
            outcome: outcome(r)?,
        },
        17 => {
            let version_major = r.u8()?;
            let version_minor = r.u8()?;
            let max_texture_size = r.u32()?;
            let max_texture_units = r.u32()?;
            let anisotropic_filtering = r.bool()?;
            let float_color_buffer = r.bool()?;
            let depth_texture = r.bool()?;
            let n = r.count()?;
            let mut extensions = Vec::new();
            for _ in 0..n {
                extensions.push(r.text()?);
            }
            HostEvent::GlContextCreated {
                capabilities: GlCapabilities {
                    version_major,
                    version_minor,
                    max_texture_size,
                    max_texture_units,
                    anisotropic_filtering,
                    float_color_buffer,
                    depth_texture,
                    extensions,
                },
                canvas: read_canvas(r)?,
            }
        }
        18 => HostEvent::GlContextLost,
        19 => HostEvent::AudioOutputOpened {
            config: AudioOutputConfig {
                sample_rate: r.u32()?,
                channels: r.u8()?,
            },
            latency_ms: r.u32()?,
        },
        20 => HostEvent::AudioOutputUnderrun {
            frames_missing: r.u32()?,
        },
        21 => HostEvent::AudioOutputClosed {
            outcome: outcome(r)?,
        },
        22 => HostEvent::AudioCaptureStarted {
            sample_rate: r.u32()?,
            channels: r.u8()?,
        },
        23 => {
            let n = r.count()?;
            let mut samples = Vec::new();
            for _ in 0..n {
                samples.push(r.i16()?);
            }
            HostEvent::AudioCaptureFrames {
                samples,
                sample_rate: r.u32()?,
                channels: r.u8()?,
                time_ms: r.u32()?,
            }
        }
        24 => HostEvent::AudioCaptureEnded {
            outcome: outcome(r)?,
        },
        25 => HostEvent::StoragePersistence {
            persistent: r.bool()?,
            usage_bytes: r.u64()?,
            quota_bytes: if r.bool()? { Some(r.u64()?) } else { None },
        },
        26 => HostEvent::EndpointStateChanged {
            endpoint: r.u64()?,
            display: r.text()?,
            state: match r.u8()? {
                0 => EndpointState::Connecting,
                1 => EndpointState::Open,
                2 => EndpointState::Closed,
                3 => EndpointState::Failed,
                t => return Err(WireError::UnknownTag(t)),
            },
        },
        t => return Err(WireError::UnknownTag(t)),
    })
}

fn write_storage_value(w: &mut Writer, value: &StorageValue) {
    match value {
        StorageValue::Bytes(b) => {
            w.u8(0);
            w.bytes(b);
        }
        StorageValue::Names(names) => {
            w.u8(1);
            w.count(names.len());
            for n in names {
                w.text(n);
            }
        }
        StorageValue::Written { persisted } => {
            w.u8(2);
            w.bool(*persisted);
        }
        StorageValue::Quota {
            usage_bytes,
            quota_bytes,
            persistent,
        } => {
            w.u8(3);
            w.u64(*usage_bytes);
            match quota_bytes {
                Some(q) => {
                    w.bool(true);
                    w.u64(*q);
                }
                None => w.bool(false),
            }
            w.bool(*persistent);
        }
        StorageValue::Done => w.u8(4),
        StorageValue::Pack {
            handle,
            size_bytes,
            persisted,
        } => {
            w.u8(5);
            w.u32(*handle);
            w.u64(*size_bytes);
            w.bool(*persisted);
        }
    }
}
fn read_storage_value(r: &mut Reader) -> Result<StorageValue, WireError> {
    Ok(match r.u8()? {
        0 => StorageValue::Bytes(r.bytes()?),
        1 => {
            let n = r.count()?;
            let mut names = Vec::new();
            for _ in 0..n {
                names.push(r.text()?);
            }
            StorageValue::Names(names)
        }
        2 => StorageValue::Written {
            persisted: r.bool()?,
        },
        3 => StorageValue::Quota {
            usage_bytes: r.u64()?,
            quota_bytes: if r.bool()? { Some(r.u64()?) } else { None },
            persistent: r.bool()?,
        },
        4 => StorageValue::Done,
        5 => StorageValue::Pack {
            handle: r.u32()?,
            size_bytes: r.u64()?,
            persisted: r.bool()?,
        },
        t => return Err(WireError::UnknownTag(t)),
    })
}
fn write_storage_error(w: &mut Writer, error: &StorageError) {
    match error {
        StorageError::NotFound => w.u8(0),
        StorageError::Denied => w.u8(1),
        StorageError::Unavailable => w.u8(2),
        StorageError::QuotaExceeded {
            needed_bytes,
            available_bytes,
        } => {
            w.u8(3);
            w.u64(*needed_bytes);
            match available_bytes {
                Some(a) => {
                    w.bool(true);
                    w.u64(*a);
                }
                None => w.bool(false),
            }
        }
        StorageError::Network => w.u8(4),
        StorageError::HttpStatus(s) => {
            w.u8(5);
            w.u16(*s);
        }
        StorageError::Cancelled => w.u8(6),
        StorageError::TooLarge => w.u8(7),
        StorageError::Failed(text) => {
            w.u8(8);
            w.text(text);
        }
    }
}
fn read_storage_error(r: &mut Reader) -> Result<StorageError, WireError> {
    Ok(match r.u8()? {
        0 => StorageError::NotFound,
        1 => StorageError::Denied,
        2 => StorageError::Unavailable,
        3 => StorageError::QuotaExceeded {
            needed_bytes: r.u64()?,
            available_bytes: if r.bool()? { Some(r.u64()?) } else { None },
        },
        4 => StorageError::Network,
        5 => StorageError::HttpStatus(r.u16()?),
        6 => StorageError::Cancelled,
        7 => StorageError::TooLarge,
        8 => StorageError::Failed(r.text()?),
        t => return Err(WireError::UnknownTag(t)),
    })
}

pub fn encode_frame_input(frame: &FrameInput) -> Vec<u8> {
    let mut w = Writer::new();
    w.u32(frame.now_ms);
    w.u32(frame.hidden_ms);
    w.bool(frame.gamepads_revealed);
    w.count(frame.events.len());
    for event in &frame.events {
        write_event(&mut w, event);
    }
    w.count(frame.controllers.len());
    for c in &frame.controllers {
        w.u32(c.id);
        w.bool(c.connected);
        w.u8(match c.mapping {
            ControllerMapping::Standard => 0,
            ControllerMapping::NonStandard => 1,
        });
        w.u8(c.button_count);
        w.u8(c.axis_count);
        w.u32(c.buttons);
        for axis in c.axes {
            w.i16(axis);
        }
        for trigger in c.triggers {
            w.u16(trigger);
        }
    }
    w.count(frame.storage.len());
    for completion in &frame.storage {
        w.u64(completion.id);
        match &completion.result {
            Ok(value) => {
                w.bool(true);
                write_storage_value(&mut w, value);
            }
            Err(error) => {
                w.bool(false);
                write_storage_error(&mut w, error);
            }
        }
    }
    w.count(frame.storage_progress.len());
    for p in &frame.storage_progress {
        w.u64(p.id);
        w.u64(p.received_bytes);
        match p.total_bytes {
            Some(t) => {
                w.bool(true);
                w.u64(t);
            }
            None => w.bool(false),
        }
    }
    w.count(frame.random.len());
    for random in &frame.random {
        w.u64(random.id);
        w.bytes(&random.bytes);
    }
    w.buf
}

pub fn decode_frame_input(buf: &[u8]) -> Result<FrameInput, WireError> {
    let mut r = Reader::new(buf)?;
    let now_ms = r.u32()?;
    let hidden_ms = r.u32()?;
    let gamepads_revealed = r.bool()?;
    let n = r.count()?;
    let mut events = Vec::new();
    for _ in 0..n {
        events.push(read_event(&mut r)?);
    }
    let n = r.count()?;
    let mut controllers = Vec::new();
    for _ in 0..n {
        controllers.push(ControllerSnapshot {
            id: r.u32()?,
            connected: r.bool()?,
            mapping: match r.u8()? {
                0 => ControllerMapping::Standard,
                1 => ControllerMapping::NonStandard,
                t => return Err(WireError::UnknownTag(t)),
            },
            button_count: r.u8()?,
            axis_count: r.u8()?,
            buttons: r.u32()?,
            axes: [r.i16()?, r.i16()?, r.i16()?, r.i16()?],
            triggers: [r.u16()?, r.u16()?],
        });
    }
    let n = r.count()?;
    let mut storage = Vec::new();
    for _ in 0..n {
        let id = r.u64()?;
        let result = if r.bool()? {
            Ok(read_storage_value(&mut r)?)
        } else {
            Err(read_storage_error(&mut r)?)
        };
        storage.push(StorageCompletion { id, result });
    }
    let n = r.count()?;
    let mut storage_progress = Vec::new();
    for _ in 0..n {
        storage_progress.push(StorageProgress {
            id: r.u64()?,
            received_bytes: r.u64()?,
            total_bytes: if r.bool()? { Some(r.u64()?) } else { None },
        });
    }
    let n = r.count()?;
    let mut random = Vec::new();
    for _ in 0..n {
        random.push(RandomCompletion {
            id: r.u64()?,
            bytes: r.bytes()?,
        });
    }
    r.finish()?;
    Ok(FrameInput {
        now_ms,
        hidden_ms,
        gamepads_revealed,
        events,
        controllers,
        storage,
        storage_progress,
        random,
    })
}

fn write_storage_request(w: &mut Writer, request: &StorageRequest) {
    w.u64(request.id);
    w.u8(match request.kind {
        StorageKind::Fetch => 0,
        StorageKind::Read => 1,
        StorageKind::Write => 2,
        StorageKind::Append => 3,
        StorageKind::Flush => 4,
        StorageKind::Delete => 5,
        StorageKind::List => 6,
        StorageKind::Quota => 7,
        StorageKind::ReleasePack => 8,
    });
    w.u8(match request.class {
        StorageClass::PackCache => 0,
        StorageClass::UserState => 1,
    });
    w.u8(match request.durability {
        StorageDurability::BestEffort => 0,
        StorageDurability::Flush => 1,
    });
    w.text(&request.path);
    w.bytes(&request.bytes);
    // Appended after the original fields: present flag, then text.
    match &request.expected_checksum {
        Some(checksum) => {
            w.bool(true);
            w.text(checksum);
        }
        None => w.bool(false),
    }
}

pub fn encode_host_requests(requests: &[HostRequest]) -> Vec<u8> {
    let mut w = Writer::new();
    w.count(requests.len());
    for request in requests {
        match request {
            HostRequest::Log { text } => {
                w.u8(0);
                w.text(text);
            }
            HostRequest::Storage(req) => {
                w.u8(1);
                write_storage_request(&mut w, req);
            }
            HostRequest::SetPointerLock { locked } => {
                w.u8(2);
                w.bool(*locked);
            }
            HostRequest::SetFullscreen { fullscreen } => {
                w.u8(3);
                w.bool(*fullscreen);
            }
            HostRequest::Rumble {
                controller,
                strong,
                weak,
                duration_ms,
            } => {
                w.u8(4);
                w.u32(*controller);
                w.u16(*strong);
                w.u16(*weak);
                w.u32(*duration_ms);
            }
            HostRequest::WriteClipboard { text } => {
                w.u8(5);
                w.text(text);
            }
            HostRequest::ReadClipboard { id } => {
                w.u8(6);
                w.u64(*id);
            }
            HostRequest::CancelStorage { id } => {
                w.u8(7);
                w.u64(*id);
            }
            HostRequest::Random { id, len } => {
                w.u8(8);
                w.u64(*id);
                w.u32(*len);
            }
            HostRequest::CreateGlContext { attributes } => {
                w.u8(9);
                w.bool(attributes.alpha);
                w.u8(attributes.depth_bits);
                w.u8(attributes.stencil_bits);
                w.bool(attributes.antialias);
                w.bool(attributes.preserve_drawing_buffer);
                w.u8(match attributes.power_preference {
                    GlPowerPreference::Default => 0,
                    GlPowerPreference::LowPower => 1,
                    GlPowerPreference::HighPerformance => 2,
                });
            }
            HostRequest::OpenAudioOutput { config } => {
                w.u8(10);
                w.u32(config.sample_rate);
                w.u8(config.channels);
            }
            HostRequest::SubmitAudio {
                ring_frame,
                samples,
            } => {
                w.u8(11);
                w.u32(*ring_frame);
                w.count(samples.len());
                for s in samples {
                    w.i16(*s);
                }
            }
            HostRequest::CloseAudioOutput => w.u8(12),
            HostRequest::SetAudioCapture { enabled } => {
                w.u8(13);
                w.bool(*enabled);
            }
            HostRequest::SetWindowTitle { title } => {
                w.u8(14);
                w.text(title);
            }
            HostRequest::SetCursor { cursor } => {
                w.u8(15);
                w.u8(match cursor {
                    CursorShape::Default => 0,
                    CursorShape::Pointer => 1,
                    CursorShape::Text => 2,
                    CursorShape::Crosshair => 3,
                    CursorShape::None => 4,
                });
            }
            HostRequest::SetTextInput { enabled, rect } => {
                w.u8(16);
                w.bool(*enabled);
                match rect {
                    Some(rect) => {
                        w.bool(true);
                        w.i32(rect.x);
                        w.i32(rect.y);
                        w.u32(rect.width);
                        w.u32(rect.height);
                    }
                    None => w.bool(false),
                }
            }
            HostRequest::CloseEndpoint { endpoint } => {
                w.u8(17);
                w.u64(*endpoint);
            }
            HostRequest::MumbleValues {
                version,
                avatar_position,
                avatar_front,
                avatar_top,
                camera_position,
                camera_front,
                camera_top,
                suppress_voip_capture,
            } => {
                w.u8(18);
                w.u32(*version);
                for v in [
                    avatar_position,
                    avatar_front,
                    avatar_top,
                    camera_position,
                    camera_front,
                    camera_top,
                ] {
                    for component in v {
                        w.f32(*component);
                    }
                }
                w.bool(*suppress_voip_capture);
            }
            HostRequest::Gamma {
                exponent,
                intensity,
                enabled,
            } => {
                w.u8(19);
                w.f32(*exponent);
                w.f32(*intensity);
                w.bool(*enabled);
            }
            HostRequest::Present => w.u8(20),
            HostRequest::Fatal(fault) => {
                w.u8(21);
                w.u8(match fault.code {
                    FaultCode::EngineError => 0,
                    FaultCode::OutOfMemory => 1,
                    FaultCode::HostUnavailable => 2,
                    FaultCode::BadContent => 3,
                });
                w.text(&fault.message);
            }
            HostRequest::Exit => w.u8(22),
        }
    }
    w.buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn frame_input_round_trips_every_leg() {
        let frame = FrameInput {
            now_ms: 1234,
            hidden_ms: 50,
            gamepads_revealed: true,
            events: vec![
                HostEvent::Resize(CanvasSize {
                    width: 800,
                    height: 600,
                    scale_milli: 2000,
                }),
                HostEvent::Key(KeyEvent {
                    key: 363,
                    down: true,
                    repeat: false,
                    time_ms: 1,
                }),
                HostEvent::Text {
                    text: String::from("hi"),
                    time_ms: 2,
                },
                HostEvent::GlContextCreated {
                    capabilities: GlCapabilities {
                        version_major: 3,
                        version_minor: 0,
                        max_texture_size: 8192,
                        max_texture_units: 16,
                        anisotropic_filtering: true,
                        float_color_buffer: false,
                        depth_texture: true,
                        extensions: vec![String::from("EXT_x")],
                    },
                    canvas: CanvasSize {
                        width: 800,
                        height: 600,
                        scale_milli: 1000,
                    },
                },
                HostEvent::AudioCaptureFrames {
                    samples: vec![1, -2, 3],
                    sample_rate: 48000,
                    channels: 1,
                    time_ms: 3,
                },
                HostEvent::DropFile {
                    name: String::from("a.pk3"),
                    bytes: vec![9, 8],
                },
            ],
            controllers: vec![ControllerSnapshot {
                id: 0,
                connected: true,
                mapping: ControllerMapping::Standard,
                button_count: 17,
                axis_count: 4,
                buttons: 5,
                axes: [1, -2, 3, -4],
                triggers: [10, 20],
            }],
            storage: vec![
                StorageCompletion {
                    id: 7,
                    result: Ok(StorageValue::Bytes(vec![1, 2])),
                },
                StorageCompletion {
                    id: 8,
                    result: Err(StorageError::HttpStatus(404)),
                },
            ],
            storage_progress: vec![StorageProgress {
                id: 9,
                received_bytes: 10,
                total_bytes: Some(100),
            }],
            random: vec![RandomCompletion {
                id: 3,
                bytes: vec![4, 5],
            }],
        };
        let bytes = encode_frame_input(&frame);
        assert_eq!(decode_frame_input(&bytes).unwrap(), frame);
        let mut bad = bytes.clone();
        bad[0] = b'X';
        assert_eq!(decode_frame_input(&bad), Err(WireError::BadMagic));
        assert_eq!(
            decode_frame_input(&bytes[..bytes.len() - 1]),
            Err(WireError::Truncated)
        );
    }

    #[test]
    fn host_requests_encode_with_magic_and_count() {
        let bytes = encode_host_requests(&[
            HostRequest::Present,
            HostRequest::Gamma {
                exponent: 0.5,
                intensity: 1.0,
                enabled: true,
            },
            HostRequest::Exit,
        ]);
        assert_eq!(&bytes[..4], WIRE_MAGIC);
        assert_eq!(bytes[4], WIRE_VERSION);
        assert_eq!(u32::from_le_bytes(bytes[5..9].try_into().unwrap()), 3);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
    }

    /// A frame whose only content is one pack completion, with a size
    /// past `u32` so the 64-bit field is exercised. `web/host.test.mjs`
    /// pins the same bytes, so the two encoders cannot drift.
    fn pack_frame() -> FrameInput {
        FrameInput {
            now_ms: 1,
            storage: vec![StorageCompletion {
                id: 2,
                result: Ok(StorageValue::Pack {
                    handle: 3,
                    size_bytes: 5_000_000_000,
                    persisted: true,
                }),
            }],
            ..FrameInput::default()
        }
    }

    const PACK_FRAME_HEX: &str = "4944543301010000000000000000000000000000000001000000020000000000000001050300000000f2052a01000000010000000000000000";

    #[test]
    fn pack_value_takes_tag_5_and_round_trips() {
        let frame = pack_frame();
        let bytes = encode_frame_input(&frame);
        assert_eq!(decode_frame_input(&bytes).unwrap(), frame);
        assert_eq!(hex(&bytes), PACK_FRAME_HEX, "pinned in web/host.test.mjs");
        // Older tags keep their meaning: Done is still 4 and Written 2.
        for (value, tag) in [
            (StorageValue::Done, 4u8),
            (StorageValue::Written { persisted: true }, 2),
        ] {
            let mut other = pack_frame();
            other.storage[0].result = Ok(value.clone());
            let encoded = encode_frame_input(&other);
            assert_eq!(decode_frame_input(&encoded).unwrap(), other);
            // The completion is `id u64, ok flag, tag`: tag follows them.
            let at = encoded
                .windows(9)
                .position(|w| w == [2, 0, 0, 0, 0, 0, 0, 0, 1]);
            assert_eq!(encoded[at.unwrap() + 9], tag);
        }
        // Truncating inside the pack value is a decode error.
        assert_eq!(
            decode_frame_input(&bytes[..bytes.len() - 1]),
            Err(WireError::Truncated)
        );
    }

    /// `IDT3`, version 1, one request, tag 1 (storage), id 7, kind 8
    /// (`ReleasePack`), class 0, durability 0, path `p.pk3`, no bytes.
    fn release_request_prefix() -> Vec<u8> {
        let mut prefix = Vec::new();
        prefix.extend_from_slice(b"IDT3");
        prefix.push(WIRE_VERSION);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.push(1);
        prefix.extend_from_slice(&7u64.to_le_bytes());
        prefix.extend_from_slice(&[8, 0, 0]);
        prefix.extend_from_slice(&5u32.to_le_bytes());
        prefix.extend_from_slice(b"p.pk3");
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix
    }

    fn release_request(expected_checksum: Option<&str>) -> Vec<u8> {
        encode_host_requests(&[HostRequest::Storage(StorageRequest {
            id: 7,
            kind: StorageKind::ReleasePack,
            class: StorageClass::PackCache,
            durability: StorageDurability::BestEffort,
            path: String::from("p.pk3"),
            bytes: Vec::new(),
            expected_checksum: expected_checksum.map(String::from),
        })])
    }

    #[test]
    fn release_pack_request_takes_kind_8_and_appends_the_checksum() {
        let mut expected = release_request_prefix();
        expected.push(1);
        expected.extend_from_slice(&2u32.to_le_bytes());
        expected.extend_from_slice(b"ab");
        assert_eq!(release_request(Some("ab")), expected);
        assert_eq!(
            hex(&expected),
            RELEASE_REQUEST_HEX,
            "pinned in web/host.test.mjs"
        );

        // No checksum is one zero flag after the original fields.
        let mut expected = release_request_prefix();
        expected.push(0);
        assert_eq!(release_request(None), expected);
    }

    const RELEASE_REQUEST_HEX: &str =
        "49445433010100000001070000000000000008000005000000702e706b330000000001020000006162";
}
