"""Generate deterministic synthetic WAV assets for the sound oracle.

All files are written to `{out}/corpus/` at runtime; no assets are committed.
"""
import math
import struct
from pathlib import Path


def make_wav(channels: int, rate: int, bits: int, pcm: bytes,
             extra_fmt: bytes = b"", junk: bytes | None = None) -> bytes:
    out = bytearray()
    out += b"RIFF"
    out += struct.pack("<I", 0)
    out += b"WAVE"

    fmt_len = 16 + len(extra_fmt)
    out += b"fmt "
    out += struct.pack("<I", fmt_len)
    block_align = channels * (bits // 8)
    byte_rate = rate * block_align
    out += struct.pack("<HHIIHH", 1, channels, rate, byte_rate, block_align, bits)
    out += extra_fmt

    if junk is not None:
        out += b"JUNK"
        out += struct.pack("<I", len(junk))
        out += junk
        if len(junk) & 1:
            out += b"\x00"

    out += b"data"
    out += struct.pack("<I", len(pcm))
    out += pcm
    struct.pack_into("<I", out, 4, len(out) - 8)
    return bytes(out)


def wave16(frames: int, channels: int, freq_l: float, freq_r: float = 0.0,
           rate: int = 22050, amp: int = 16000) -> bytes:
    out = bytearray()
    for i in range(frames):
        t = i / rate
        vl = int(math.sin(2.0 * math.pi * freq_l * t) * amp + 2000 * math.cos(2.0 * math.pi * (freq_l * 1.5) * t))
        vl = max(-32767, min(32767, vl))
        if channels == 1:
            out += struct.pack("<h", vl)
        else:
            vr = int(math.cos(2.0 * math.pi * freq_r * t) * amp)
            vr = max(-32767, min(32767, vr))
            out += struct.pack("<hh", vl, vr)
    return bytes(out)


def wave8(frames: int, freq: float, rate: int = 11025) -> bytes:
    out = bytearray()
    for i in range(frames):
        t = i / rate
        v = int(128 + 95 * math.sin(2.0 * math.pi * freq * t))
        out.append(max(0, min(255, v)))
    return bytes(out)


def write(root: Path, rel: str, data: bytes) -> None:
    p = root / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data)


def generate(root: Path) -> None:
    # Default sound registered into slot 0 by S_BeginRegistration.
    write(root, "sound/feedback/hit.wav",
          make_wav(1, 22050, 16, wave16(1024, 1, 660.0, rate=22050, amp=14000)))

    # Standard 16-bit mono 22050 Hz.
    write(root, "sound/test_mono16_22k.wav",
          make_wav(1, 22050, 16, wave16(2048, 1, 440.0, rate=22050, amp=18000)))

    # 8-bit unsigned mono 11025 Hz (exercises 8-bit expansion + 2x upsampling).
    write(root, "sound/test_mono8_11k.wav",
          make_wav(1, 11025, 8, wave8(1024, 330.0, rate=11025)))

    # 16-bit mono 44100 Hz (exercises 2x downsampling at 22050 Hz and 1:1 at 44100 Hz).
    write(root, "sound/test_mono16_44k.wav",
          make_wav(1, 44100, 16, wave16(4096, 1, 523.25, rate=44100, amp=16000)))

    # 16-bit stereo 22050 Hz (distinct L/R channels).
    write(root, "sound/test_stereo16_22k.wav",
          make_wav(2, 22050, 16, wave16(2048, 2, 310.0, 770.0, rate=22050, amp=15000)))

    # Extended 18-byte fmt chunk + odd-length JUNK chunk before data.
    write(root, "sound/test_extfmt_junk.wav",
          make_wav(1, 22050, 16, wave16(1024, 1, 880.0, rate=22050, amp=12000),
                   extra_fmt=b"\x00\x00", junk=b"odd7len"))

    # Exact 1024-frame loop (matches C SND_CHUNK_SIZE boundary for Doppler parity).
    write(root, "sound/test_loop_1024.wav",
          make_wav(1, 22050, 16, wave16(1024, 1, 220.0, rate=22050, amp=15000)))

    # Two C chunks, so a Doppler loop has to cross from one to the next.
    write(root, "sound/test_loop_2048.wav",
          make_wav(1, 22050, 16, wave16(2048, 1, 150.0, rate=22050, amp=15000)))

    # Not a multiple of the C chunk size: the last chunk is padded with silence.
    write(root, "sound/test_loop_1500.wav",
          make_wav(1, 22050, 16, wave16(1500, 1, 180.0, rate=22050, amp=15000)))

    # Valid WAV header with zero-byte data payload (triggers zero-length loop ERR_DROP).
    write(root, "sound/test_zero.wav",
          make_wav(1, 22050, 16, b""))

    # Malformed WAV fixtures.
    write(root, "sound/bad_short.wav", b"RIFF\x00\x00")
    write(root, "sound/bad_bits.wav", make_wav(1, 22050, 4, b"\x00\x00\x00\x00"))
    write(root, "sound/bad_nodata.wav",
          b"RIFF\x24\x00\x00\x00WAVEfmt \x10\x00\x00\x00"
          b"\x01\x00\x01\x00\x22\x56\x00\x00\x44\xac\x00\x00\x02\x00\x10\x00")
    neg = bytearray(make_wav(1, 22050, 16, b"\x00\x00\x00\x00"))
    struct.pack_into("<i", neg, 16, -8)
    write(root, "sound/bad_negchunk.wav", bytes(neg))

    # Background music intro & loop WAV tracks (22050 Hz stereo 16-bit).
    write(root, "music/intro.wav",
          make_wav(2, 22050, 16, wave16(6144, 2, 261.63, 329.63, rate=22050, amp=11000)))
    write(root, "music/loop.wav",
          make_wav(2, 22050, 16, wave16(6144, 2, 392.00, 523.25, rate=22050, amp=13000)))

    # Music that can never fill the stream (Rust only, see driver.c): a sample
    # size the mixer does not have, less than one frame, and no samples.
    write(root, "music/bits24.wav", make_wav(2, 22050, 24, b"\x11\x22\x33" * 2048))
    write(root, "music/subframe.wav", make_wav(2, 22050, 16, b"\x11\x22"))
    write(root, "music/empty.wav", make_wav(2, 22050, 16, b""))
