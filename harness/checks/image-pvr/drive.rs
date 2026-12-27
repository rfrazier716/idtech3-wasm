//! Rust arm for the image-pvr check (E5 re-root): calls
//! rust/formats `image::Picture` with `Format::Pvr` natively,
//! never the binder. The reporting of `tr_image_rust.c` and
//! the line format of driver.c are mirrored here so both arms
//! print identical lines over the same corpus list. Faults
//! 1-11 mirror faults.c at the open/decode boundary; fault
//! 12 is the does-nothing library from stub.c.
//!
//! usage: drive FAULT LIST     (LIST is a file with one path per line)

use std::io::Write;
use std::path::{Path, PathBuf};

use formats::image::{Format, Picture, Refusal};

const ERR_DROP: i32 = 1;

// idt3_refusal_t in tr_image_rust.h, as binder/src/legacy/image.rs coded it.
const ACCEPTED: u32 = 0;
const NO_HEADER: u32 = 1;
const SIZE: u32 = 3;
const CODING: u32 = 12;
const ARRANGEMENT: u32 = 13;

#[derive(Clone, Copy, Default)]
struct Found {
    width: u32,
    height: u32,
    detail: u32,
}

fn code(refusal: Refusal) -> (u32, u32) {
    match refusal {
        Refusal::NoHeader => (NO_HEADER, 0),
        Refusal::Cut => (2, 0),
        Refusal::Size => (SIZE, 0),
        Refusal::Variant => (4, 0),
        Refusal::ColorMap => (5, 0),
        Refusal::Depth(bits) => (6, bits.into()),
        Refusal::FileSize(bytes) => (7, bytes),
        Refusal::Offset => (8, 0),
        Refusal::Compressed => (9, 0),
        Refusal::NoPalette => (10, 0),
        Refusal::Damaged => (11, 0),
        Refusal::Coding(kind) => (CODING, kind.into()),
        Refusal::Arrangement(kind) => (ARRANGEMENT, kind.into()),
    }
}

/// Report in tr_image_rust.c for PVR: the error text if the
/// refusal drops, as ri.Error longjmps out of driver.c. Other
/// refusals are silent.
fn report(refusal: u32, detail: u32, name: &str) -> Option<String> {
    match refusal {
        CODING => Some(format!(
            "LoadPVR: unsupported pixel type 0x{detail:02x} ({name})"
        )),
        ARRANGEMENT => Some(format!(
            "LoadPVR: unsupported image type 0x{detail:02x} ({name})"
        )),
        NO_HEADER => Some(format!(
            "LoadPVR: magic identifier does not match expected ({name})"
        )),
        _ => None,
    }
}

/// idt3_rs_image_open with faults.c around it. Also returns
/// `last`, the found faults.c kept for the decode faults.
fn open(fault: i32, file: &[u8]) -> (u32, Found, Found) {
    if fault == 12 {
        // stub.c: found zeroed, accepted.
        return (ACCEPTED, Found::default(), Found::default());
    }
    let (mut refusal, mut found) = match Picture::open(Format::Pvr, file) {
        Ok(picture) => (
            ACCEPTED,
            Found {
                width: picture.width,
                height: picture.height,
                detail: 0,
            },
        ),
        Err(why) => {
            let (refusal, detail) = code(why);
            (
                refusal,
                Found {
                    detail,
                    ..Found::default()
                },
            )
        }
    };
    let mut last = found;
    match fault {
        1 if refusal == CODING => refusal = ARRANGEMENT,
        2 if refusal == NO_HEADER => refusal = CODING,
        3 => found.detail = 0,
        4 => {
            std::mem::swap(&mut found.width, &mut found.height);
            last = found;
        }
        _ => {}
    }
    (refusal, found, last)
}

/// idt3_rs_image_decode with faults.c around it. `rgba` is the
/// 0xa5-filled allocation of driver.c: pixels a PVR picture
/// never writes keep it, and are hashed.
fn decode(fault: i32, file: &[u8], last: Found, rgba: &mut [u8]) -> u32 {
    if fault == 12 {
        return ACCEPTED;
    }
    let decoded = Picture::open(Format::Pvr, file).and_then(|picture| {
        let size = picture.size();
        picture.decode(&mut rgba[..size])
    });
    if let Err(why) = decoded {
        return if fault == 5 { ACCEPTED } else { code(why).0 };
    }
    if fault == 6 {
        return SIZE;
    }
    let size = last.width as usize * last.height as usize * 4;
    for i in (0..size).step_by(4) {
        let red = rgba[i];
        if fault == 7 {
            rgba[i] = rgba[i + 2];
            rgba[i + 2] = red;
        }
        if fault == 8 && rgba[i + 3] == 15 {
            rgba[i + 3] = 255;
        }
        if fault == 9 && rgba[i + 3] == 0 {
            rgba[i + 3] = 255;
        }
        if fault == 10 && rgba[i] == 0xa5 {
            rgba[i] = 0;
        }
    }
    if fault == 11 && size > 0 {
        rgba[size - 4] ^= 1;
    }
    ACCEPTED
}

/// LoadPicture in tr_image_rust.c, printed as driver.c Load.
fn load(out: &mut Vec<u8>, fault: i32, root: &Path, name: &str) {
    out.extend_from_slice(format!("{name}: ").as_bytes());
    let Ok(file) = std::fs::read(root.join(name)) else {
        // No file: pic NULL, width and height 0.
        out.extend_from_slice(b"0x0 no picture\n");
        return;
    };
    let (mut refusal, found, last) = open(fault, &file);
    let mut rgba = Vec::new();
    if refusal == ACCEPTED {
        // ri.Malloc in driver.c fills new memory with 0xa5.
        rgba = vec![0xa5; found.width as usize * found.height as usize * 4];
        refusal = decode(fault, &file, last, &mut rgba);
    }
    if refusal != ACCEPTED {
        if let Some(error) = report(refusal, found.detail, name) {
            out.extend_from_slice(format!("error {ERR_DROP} {error}\n").as_bytes());
        } else {
            out.extend_from_slice(b"0x0 no picture\n");
        }
        return;
    }
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in &rgba {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    out.extend_from_slice(format!("{}x{} {hash:016x}\n", found.width, found.height).as_bytes());
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let list = PathBuf::from(args.get(2).expect("usage: drive FAULT LIST"));
    let root = list.parent().unwrap_or(Path::new(".")).to_path_buf();
    let names = std::fs::read_to_string(&list).expect("cannot read the list");
    let mut out = Vec::new();
    for name in names.lines() {
        load(&mut out, fault, &root, name);
    }
    out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&out).unwrap();
}
