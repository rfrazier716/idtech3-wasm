//! Codec extension resolution order (`wav` -> `ogg` -> `opus`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Supported audio container formats in fallback priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecKind {
    Wav,
    Ogg,
    Opus,
}

impl CodecKind {
    pub const ALL: [Self; 3] = [Self::Wav, Self::Ogg, Self::Opus];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Ogg => "ogg",
            Self::Opus => "opus",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        if ext.eq_ignore_ascii_case("wav") {
            Some(Self::Wav)
        } else if ext.eq_ignore_ascii_case("ogg") {
            Some(Self::Ogg)
        } else if ext.eq_ignore_ascii_case("opus") {
            Some(Self::Opus)
        } else {
            None
        }
    }
}

/// One candidate path to try when opening or loading a named sound asset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProbeCandidate {
    pub codec: CodecKind,
    pub path: String,
    pub is_fallback: bool,
}

/// Split `path` into `(stem, ext)` following Quake's `COM_GetExtension` rule:
/// only a `.` occurring after the last `/` starts an extension.
pub fn split_extension(path: &str) -> (&str, Option<&str>) {
    let last_slash = path.rfind('/');
    let Some(dot) = path.rfind('.') else {
        return (path, None);
    };
    if last_slash.is_some_and(|slash| slash >= dot) {
        return (path, None);
    }
    let ext = &path[dot + 1..];
    if ext.is_empty() {
        (path, None)
    } else {
        (&path[..dot], Some(ext))
    }
}

/// Build the ordered list of `(codec, filename)` probes for `name`.
pub fn build_probe_plan(name: &str) -> Vec<ProbeCandidate> {
    let mut plan = Vec::with_capacity(4);
    let (stem, ext) = split_extension(name);

    let mut skipped_codec = None;
    let base_for_fallback = if let Some(ext_str) = ext {
        if let Some(matched) = CodecKind::from_extension(ext_str) {
            plan.push(ProbeCandidate {
                codec: matched,
                path: String::from(name),
                is_fallback: false,
            });
            skipped_codec = Some(matched);
            stem
        } else {
            name
        }
    } else {
        name
    };

    for codec in CodecKind::ALL {
        if Some(codec) == skipped_codec {
            continue;
        }
        plan.push(ProbeCandidate {
            codec,
            path: format!("{base_for_fallback}.{}", codec.extension()),
            is_fallback: skipped_codec.is_some(),
        });
    }

    plan
}
