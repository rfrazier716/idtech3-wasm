//! AVI recording writer (Emscripten removal E3.1).
//!
//! Behavior contract is `engine/code/client/cl_avi.c`: RIFF
//! header written as placeholder then rewritten with real
//! counts on close, `00dc` video chunks, `01wb` audio
//! chunks buffered to one frame of PCM, `idx1` index, and
//! 2 GiB rollover to a suffixed name. The temp index file
//! becomes in-memory index accumulation; bytes leave as
//! values for the host file leg to settle in order:
//! header placeholder, chunks as produced, then on finish
//! the index bytes and the rewritten header to seek-write
//! at offset zero.
//!
//! Ownership: AVI is a file format, so the writer lives in
//! formats beside the JPEG encoder it frames. Recording
//! state, commands, and demo-only gating stay with the
//! runtime wiring slice.

use alloc::string::String;
use alloc::vec::Vec;

/// PCM capture buffer cap from `cl_avi.c`.
pub const PCM_BUFFER_SIZE: usize = 44100;

/// Recording parameters, the facts `CL_OpenAVIForWriting`
/// gathers from cvars, glconfig, and the sound backend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AviConfig {
    pub frame_rate: i32,
    pub width: i32,
    pub height: i32,
    pub motion_jpeg: bool,
    /// Audio facts when recording audio: rate, channels,
    /// bits. C records only 16-bit stereo; the wiring leg
    /// applies that gate and passes `None` otherwise.
    pub audio: Option<AviAudio>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AviAudio {
    pub rate: i32,
    pub channels: i32,
    pub bits: i32,
}

impl AviAudio {
    fn sample_size(&self) -> i32 {
        (self.bits / 8) * self.channels
    }
}

/// One index entry, `idx1` shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub id: [u8; 4],
    pub flags: u32,
    pub offset: u32,
    pub length: u32,
}

/// What finishing produces: append `index` at the end of
/// the file, then seek to zero and write `header`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AviFinish {
    pub header: Vec<u8>,
    pub index: Vec<u8>,
    pub video_frames: i32,
    pub audio_frames: i32,
}

pub struct AviWriter {
    config: AviConfig,
    file_size: i64,
    movi_offset: i64,
    movi_size: i64,
    video_frames: i32,
    audio_frames: i32,
    max_record_size: i32,
    audio_total_bytes: i32,
    index: Vec<IndexEntry>,
    pcm_buffer: Vec<u8>,
}

impl AviWriter {
    /// Open: returns the writer and the placeholder header
    /// bytes to write first. `None` when frame rate is not
    /// positive, the `cl_aviFrameRate` refusal.
    pub fn open(config: AviConfig) -> Option<(Self, Vec<u8>)> {
        if config.frame_rate <= 0 {
            return None;
        }
        let mut writer = Self {
            config,
            file_size: 0,
            movi_offset: 0,
            movi_size: 4, // For the "movi".
            video_frames: 0,
            audio_frames: 0,
            max_record_size: 0,
            audio_total_bytes: 0,
            index: Vec::new(),
            pcm_buffer: Vec::new(),
        };
        let header = writer.header_bytes();
        writer.file_size = header.len() as i64;
        Some((writer, header))
    }

    /// Rollover predicate from `CL_CheckFileSize`: true
    /// when adding `bytes_to_add` plus the index would
    /// pass 2 GiB. The frame that triggers rollover is
    /// dropped in C; wiring closes, reopens under
    /// [`rollover_name`], and does not resend it.
    pub fn should_rollover(&self, bytes_to_add: i64) -> bool {
        let new_size = self.file_size + bytes_to_add + (self.index.len() as i64 * 16) + 4;
        new_size > i32::MAX as i64
    }

    /// Write one video frame, returning chunk bytes to
    /// append. Caller checks [`Self::should_rollover`]
    /// with `8 + size + 2` first, as C does.
    pub fn write_video_frame(&mut self, frame: &[u8]) -> Vec<u8> {
        let chunk_offset = (self.file_size - self.movi_offset - 8) as u32;
        let mut chunk = Vec::with_capacity(8 + frame.len() + 1);
        chunk.extend_from_slice(b"00dc");
        chunk.extend_from_slice(&(frame.len() as u32).to_le_bytes());
        chunk.extend_from_slice(frame);
        if frame.len() % 2 == 1 {
            chunk.push(0);
        }
        self.file_size += chunk.len() as i64;
        self.movi_size += chunk.len() as i64;
        self.video_frames += 1;
        if frame.len() as i32 > self.max_record_size {
            self.max_record_size = frame.len() as i32;
        }
        self.index.push(IndexEntry {
            id: *b"00dc",
            flags: 0x0000_0010, // All frames are keyframes.
            offset: chunk_offset,
            length: frame.len() as u32,
        });
        chunk
    }

    /// Buffer PCM, returning an audio chunk once a frame
    /// of audio has accumulated, as `CL_WriteAVIAudioFrame`
    /// does. Overflow past the capture buffer truncates.
    /// No audio configured means no chunk ever.
    pub fn write_audio_frame(&mut self, pcm: &[u8]) -> Option<Vec<u8>> {
        let audio = self.config.audio?;
        let room = PCM_BUFFER_SIZE - self.pcm_buffer.len();
        let take = pcm.len().min(room);
        self.pcm_buffer.extend_from_slice(&pcm[..take]);

        // C: ceil(rate / frameRate) * sampleSize, integer
        // form for positive values.
        let samples = (audio.rate + self.config.frame_rate - 1) / self.config.frame_rate;
        let frame_bytes = (samples * audio.sample_size()) as usize;
        if self.pcm_buffer.len() < frame_bytes {
            return None;
        }
        let buffered = core::mem::take(&mut self.pcm_buffer);
        let chunk_offset = (self.file_size - self.movi_offset - 8) as u32;
        let mut chunk = Vec::with_capacity(8 + buffered.len() + 1);
        chunk.extend_from_slice(b"01wb");
        chunk.extend_from_slice(&(buffered.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&buffered);
        if buffered.len() % 2 == 1 {
            chunk.push(0);
        }
        self.file_size += chunk.len() as i64;
        self.movi_size += chunk.len() as i64;
        self.audio_frames += 1;
        self.audio_total_bytes += buffered.len() as i32;
        self.index.push(IndexEntry {
            id: *b"01wb",
            flags: 0,
            offset: chunk_offset,
            length: buffered.len() as u32,
        });
        Some(chunk)
    }

    pub fn video_frames(&self) -> i32 {
        self.video_frames
    }

    pub fn audio_frames(&self) -> i32 {
        self.audio_frames
    }

    pub fn index(&self) -> &[IndexEntry] {
        &self.index
    }

    /// Close: index chunk bytes to append, then the real
    /// header with counts, RIFF size, and movi size
    /// patched, to write at offset zero.
    pub fn finish(mut self) -> AviFinish {
        let mut index = Vec::with_capacity(8 + self.index.len() * 16);
        index.extend_from_slice(b"idx1");
        index.extend_from_slice(&((self.index.len() * 16) as u32).to_le_bytes());
        for entry in &self.index {
            index.extend_from_slice(&entry.id);
            index.extend_from_slice(&entry.flags.to_le_bytes());
            index.extend_from_slice(&entry.offset.to_le_bytes());
            index.extend_from_slice(&entry.length.to_le_bytes());
        }
        self.file_size += index.len() as i64;

        let mut header = self.header_bytes();
        header[4..8].copy_from_slice(&((self.file_size - 8) as u32).to_le_bytes());
        let movi_size_at = (self.movi_offset + 4) as usize;
        header[movi_size_at..movi_size_at + 4]
            .copy_from_slice(&(self.movi_size as u32).to_le_bytes());
        AviFinish {
            header,
            index,
            video_frames: self.video_frames,
            audio_frames: self.audio_frames,
        }
    }

    /// Header bytes exactly as `CL_WriteAVIHeader` lays
    /// them out, ending after the `movi` list opener.
    /// Records `movi_offset` as a side effect, as C does.
    fn header_bytes(&mut self) -> Vec<u8> {
        let c = self.config;
        let frame_period = (1_000_000.0f32 / c.frame_rate as f32) as i32;
        let mut b = Vec::with_capacity(512);
        let mut chunk_stack: Vec<usize> = Vec::new();
        let start = |b: &mut Vec<u8>, stack: &mut Vec<usize>, id: &[u8; 4]| {
            stack.push(b.len());
            b.extend_from_slice(id);
            b.extend_from_slice(&0u32.to_le_bytes());
        };
        let end = |b: &mut Vec<u8>, stack: &mut Vec<usize>| {
            let at = stack.pop().expect("chunk stack");
            let size = (b.len() - at - 8) as u32;
            b[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
            if b.len() % 2 == 1 {
                b.push(0);
            }
        };
        let w4 = |b: &mut Vec<u8>, x: i32| b.extend_from_slice(&x.to_le_bytes());
        let w2 = |b: &mut Vec<u8>, x: i32| b.extend_from_slice(&(x as i16).to_le_bytes());

        start(&mut b, &mut chunk_stack, b"RIFF");
        b.extend_from_slice(b"AVI ");
        start(&mut b, &mut chunk_stack, b"LIST");
        b.extend_from_slice(b"hdrl");
        b.extend_from_slice(b"avih");
        w4(&mut b, 56);
        w4(&mut b, frame_period);
        w4(&mut b, self.max_record_size * c.frame_rate);
        w4(&mut b, 0);
        w4(&mut b, 0x110); // HAS_INDEX and IS_INTERLEAVED.
        w4(&mut b, self.video_frames);
        w4(&mut b, 0);
        w4(&mut b, if c.audio.is_some() { 2 } else { 1 });
        w4(&mut b, self.max_record_size);
        w4(&mut b, c.width);
        w4(&mut b, c.height);
        for _ in 0..4 {
            w4(&mut b, 0);
        }

        start(&mut b, &mut chunk_stack, b"LIST");
        b.extend_from_slice(b"strl");
        b.extend_from_slice(b"strh");
        w4(&mut b, 56);
        b.extend_from_slice(b"vids");
        if c.motion_jpeg {
            b.extend_from_slice(b"MJPG");
        } else {
            w4(&mut b, 0);
        }
        w4(&mut b, 0);
        w4(&mut b, 0);
        w4(&mut b, 0);
        w4(&mut b, 1);
        w4(&mut b, c.frame_rate);
        w4(&mut b, 0);
        w4(&mut b, self.video_frames);
        w4(&mut b, self.max_record_size);
        w4(&mut b, -1);
        w4(&mut b, 0);
        w2(&mut b, 0);
        w2(&mut b, 0);
        w2(&mut b, c.width);
        w2(&mut b, c.height);
        b.extend_from_slice(b"strf");
        w4(&mut b, 40);
        w4(&mut b, 40);
        w4(&mut b, c.width);
        w4(&mut b, c.height);
        w2(&mut b, 1);
        w2(&mut b, 24);
        if c.motion_jpeg {
            b.extend_from_slice(b"MJPG");
            w4(&mut b, c.width * c.height);
        } else {
            w4(&mut b, 0);
            w4(&mut b, c.width * c.height * 3);
        }
        for _ in 0..4 {
            w4(&mut b, 0);
        }
        end(&mut b, &mut chunk_stack);

        if let Some(a) = c.audio {
            start(&mut b, &mut chunk_stack, b"LIST");
            b.extend_from_slice(b"strl");
            b.extend_from_slice(b"strh");
            w4(&mut b, 56);
            b.extend_from_slice(b"auds");
            w4(&mut b, 0);
            w4(&mut b, 0);
            w4(&mut b, 0);
            w4(&mut b, 0);
            w4(&mut b, a.sample_size());
            w4(&mut b, a.sample_size() * a.rate);
            w4(&mut b, 0);
            w4(&mut b, self.audio_total_bytes / a.sample_size());
            w4(&mut b, 0);
            w4(&mut b, -1);
            w4(&mut b, a.sample_size());
            for _ in 0..4 {
                w2(&mut b, 0);
            }
            b.extend_from_slice(b"strf");
            w4(&mut b, 18);
            w2(&mut b, 1); // WAV_FORMAT_PCM.
            w2(&mut b, a.channels);
            w4(&mut b, a.rate);
            w4(&mut b, a.sample_size() * a.rate);
            w2(&mut b, a.sample_size());
            w2(&mut b, a.bits);
            w2(&mut b, 0);
            end(&mut b, &mut chunk_stack);
        }
        end(&mut b, &mut chunk_stack);

        self.movi_offset = b.len() as i64;
        start(&mut b, &mut chunk_stack, b"LIST");
        b.extend_from_slice(b"movi");
        b
    }
}

/// Rollover naming from `CL_CheckFileSize`: an underscore
/// appended to the whole name, repeatedly on each rollover.
pub fn rollover_name(name: &str) -> String {
    let mut next = String::from(name);
    next.push('_');
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(audio: bool) -> AviConfig {
        AviConfig {
            frame_rate: 25,
            width: 640,
            height: 480,
            motion_jpeg: true,
            audio: audio.then_some(AviAudio {
                rate: 44100,
                channels: 2,
                bits: 16,
            }),
        }
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn open_refuses_without_frame_rate() {
        let mut c = config(false);
        c.frame_rate = 0;
        assert!(AviWriter::open(c).is_none());
    }

    #[test]
    fn header_fields_and_finish_patch() {
        let (mut writer, header) = AviWriter::open(config(true)).unwrap();
        assert_eq!(&header[0..4], b"RIFF");
        assert_eq!(&header[8..12], b"AVI ");
        assert_eq!(&header[12..16], b"LIST");
        assert_eq!(&header[20..24], b"hdrl");
        assert_eq!(&header[24..28], b"avih");
        assert_eq!(u32_at(&header, 28), 56);
        assert_eq!(u32_at(&header, 32), 40000, "microsec per frame at 25 fps");
        assert_eq!(u32_at(&header, 44), 0x110, "flags");
        assert_eq!(u32_at(&header, 56), 2, "streams with audio");
        assert!(header.windows(4).any(|w| w == b"MJPG"));
        assert_eq!(&header[header.len() - 4..], b"movi");

        let frame = [0xFF, 0xD8, 1, 2, 3]; // Odd size pads.
        let chunk = writer.write_video_frame(&frame);
        assert_eq!(&chunk[0..4], b"00dc");
        assert_eq!(u32_at(&chunk, 4), 5);
        assert_eq!(chunk.len(), 8 + 5 + 1);
        assert_eq!(writer.index()[0].flags, 0x10);
        assert_eq!(writer.index()[0].length, 5);

        let finish = writer.finish();
        assert_eq!(finish.video_frames, 1);
        assert_eq!(&finish.index[0..4], b"idx1");
        assert_eq!(u32_at(&finish.index, 4), 16);
        assert_eq!(&finish.index[8..12], b"00dc");
        let total = header.len() + chunk.len() + finish.index.len();
        assert_eq!(u32_at(&finish.header, 4) as usize, total - 8, "RIFF size");
        assert_eq!(u32_at(&finish.header, 48), 1, "total frames patched");
    }

    #[test]
    fn audio_buffers_to_one_frame() {
        let (mut writer, _) = AviWriter::open(config(true)).unwrap();
        // 44100 / 25 = 1764 samples * 4 bytes = 7056 bytes.
        assert!(writer.write_audio_frame(&[0u8; 4000]).is_none());
        let chunk = writer
            .write_audio_frame(&[0u8; 4000])
            .expect("frame of audio");
        assert_eq!(&chunk[0..4], b"01wb");
        assert_eq!(u32_at(&chunk, 4), 8000);
        assert_eq!(writer.audio_frames(), 1);
        assert_eq!(writer.index()[0].id, *b"01wb");
        assert_eq!(writer.index()[0].flags, 0);
    }

    #[test]
    fn no_audio_no_chunks() {
        let (mut writer, header) = AviWriter::open(config(false)).unwrap();
        assert_eq!(u32_at(&header, 56), 1, "one stream");
        assert!(writer.write_audio_frame(&[0u8; 8000]).is_none());
    }

    #[test]
    fn interleave_and_index_offsets() {
        let (mut writer, header) = AviWriter::open(config(true)).unwrap();
        let v1 = writer.write_video_frame(&[1u8; 100]);
        let a1 = writer.write_audio_frame(&[2u8; 7056]).unwrap();
        let v2 = writer.write_video_frame(&[3u8; 50]);
        let entries = writer.index().to_vec();
        assert_eq!(entries.len(), 3);
        // Offsets are relative to the movi list data, as C
        // computes fileSize - moviOffset - 8.
        let movi_data = header.len() as u32;
        assert_eq!(
            entries[0].offset,
            movi_data - (header.len() as u32 - 12) - 12 + 4
        );
        assert_eq!(entries[1].offset, entries[0].offset + v1.len() as u32);
        assert_eq!(entries[2].offset, entries[1].offset + a1.len() as u32);
        let _ = v2;
    }

    #[test]
    fn rollover_boundary_and_naming() {
        let (writer, _) = AviWriter::open(config(false)).unwrap();
        assert!(!writer.should_rollover(1024));
        assert!(writer.should_rollover(i32::MAX as i64));
        assert_eq!(rollover_name("videos/demo.avi"), "videos/demo.avi_");
        assert_eq!(rollover_name("videos/demo.avi_"), "videos/demo.avi__");
    }
}
