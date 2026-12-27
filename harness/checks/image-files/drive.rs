//! Rust arm for the image-files check (E5 re-root): calls
//! rust/formats `image::Picture` natively, never the binder.
//! The reporting of `tr_image_rust.c` (messages, `ERR_DROP`
//! errors, the top-down warning) and the line format of
//! driver.c are mirrored here so both arms print identical
//! lines over the same corpus list. Faults 1-21 mirror
//! faults.c at the open/decode boundary; fault 22 is the
//! does-nothing library from stub.c.
//!
//! usage: drive FAULT LIST     (LIST is a file with one path per line)

use std::io::Write;
use std::path::{Path, PathBuf};

use formats::image::{Format, Picture, Refusal};

const PRINT_ALL: i32 = 0;
const PRINT_WARNING: i32 = 2;
const ERR_DROP: i32 = 1;

// idt3_refusal_t in tr_image_rust.h, as binder/src/legacy/image.rs coded it.
const ACCEPTED: u32 = 0;
const NO_HEADER: u32 = 1;
const CUT: u32 = 2;
const SIZE: u32 = 3;
const VARIANT: u32 = 4;
const DAMAGED: u32 = 11;

#[derive(Clone, Copy, Default)]
struct Found {
    width: u32,
    height: u32,
    detail: u32,
    top_down: bool,
}

fn code(refusal: Refusal) -> (u32, u32) {
    match refusal {
        Refusal::NoHeader => (NO_HEADER, 0),
        Refusal::Cut => (CUT, 0),
        Refusal::Size => (SIZE, 0),
        Refusal::Variant => (VARIANT, 0),
        Refusal::ColorMap => (5, 0),
        Refusal::Depth(bits) => (6, bits.into()),
        Refusal::FileSize(bytes) => (7, bytes),
        Refusal::Offset => (8, 0),
        Refusal::Compressed => (9, 0),
        Refusal::NoPalette => (10, 0),
        Refusal::Damaged => (DAMAGED, 0),
        Refusal::Coding(kind) => (12, kind.into()),
        Refusal::Arrangement(kind) => (13, kind.into()),
    }
}

/// A byte of the file, or the zero the C driver's margin holds
/// past the end of a short file.
fn at(file: &[u8], index: usize) -> u8 {
    file.get(index).copied().unwrap_or(0)
}

struct Driver {
    fault: i32,
    out: Vec<u8>,
    cut_pcx: bool,
}

impl Driver {
    /// ri.Printf as driver.c records it: "[level text] ", cut at
    /// the first newline. A "PCX file truncated" message also
    /// ends the line there, as it does in driver.c.
    fn printf(&mut self, level: i32, text: &str) {
        if !self.cut_pcx {
            let text = text.split('\n').next().unwrap_or("");
            self.out
                .extend_from_slice(format!("[{level} {text}] ").as_bytes());
        }
        if text.starts_with("PCX file truncated") {
            self.cut_pcx = true;
        }
    }

    /// Report in tr_image_rust.c. Returns the error text if the
    /// refusal drops, as ri.Error longjmps out of driver.c.
    fn report(
        &mut self,
        format: Format,
        refusal: u32,
        detail: u32,
        length: usize,
        file: &[u8],
        name: &str,
    ) -> Option<String> {
        match format {
            Format::Png => {
                if refusal == SIZE {
                    self.printf(PRINT_WARNING, &format!("{name}: invalid image size\n"));
                }
                None
            }
            Format::Pcx => {
                match refusal {
                    NO_HEADER => self.printf(PRINT_ALL, &format!("PCX truncated: {name}\n")),
                    CUT => self.printf(PRINT_ALL, &format!("PCX file truncated: {name}\n")),
                    10 => self.printf(PRINT_ALL, &format!("PCX missing palette: {name}\n")),
                    _ => {
                        let width = ((u16::from(at(file, 8)) | u16::from(at(file, 9)) << 8)
                            .wrapping_add(1)) as u32;
                        let height = ((u16::from(at(file, 10)) | u16::from(at(file, 11)) << 8)
                            .wrapping_add(1)) as u32;
                        self.printf(
                            PRINT_ALL,
                            &format!(
                                "Bad or unsupported pcx file {name} ({width}x{height}@{})\n",
                                at(file, 3) as i8
                            ),
                        );
                    }
                }
                None
            }
            Format::Tga => Some(match refusal {
                NO_HEADER => format!("LoadTGA: header too short ({name})"),
                CUT => format!("LoadTGA: file truncated ({name})"),
                SIZE => format!("LoadTGA: {name} has an invalid image size"),
                5 => "LoadTGA: colormaps not supported".to_string(),
                6 if at(file, 2) != 3 => {
                    "LoadTGA: Only 32 or 24 bit images supported (no colormaps)".to_string()
                }
                6 => format!("LoadTGA: illegal pixel_size '{detail}' in file '{name}'"),
                _ => "LoadTGA: Only type 2 (RGB), 3 (gray), and 10 (RGB) TGA images supported"
                    .to_string(),
            }),
            Format::Bmp => Some(match refusal {
                NO_HEADER => format!("LoadBMP: header too short ({name})"),
                CUT => format!("LoadBMP: file truncated ({name})"),
                SIZE => format!("LoadBMP: {name} has an invalid image size"),
                8 => format!("LoadBMP: invalid offset value in header ({name})"),
                7 => format!(
                    "LoadBMP: header size does not match file size ({detail} vs. {length}) ({name})"
                ),
                9 => format!("LoadBMP: only uncompressed BMP files supported ({name})"),
                6 if detail < 8 => {
                    format!("LoadBMP: monochrome and 4-bit BMP files not supported ({name})")
                }
                6 => format!("LoadBMP: illegal pixel_size '{detail}' in file '{name}'"),
                _ => format!("LoadBMP: only Windows-style BMP files supported ({name})"),
            }),
            Format::Pvr => None,
        }
    }

    /// idt3_rs_image_open with faults.c around it. Also returns
    /// `last`, the found faults.c kept for the decode faults.
    fn open(&self, format: Format, file: &[u8]) -> (u32, Found, Found) {
        if self.fault == 22 {
            // stub.c: found zeroed, accepted.
            return (ACCEPTED, Found::default(), Found::default());
        }
        let (mut refusal, mut found) = match Picture::open(format, file) {
            Ok(picture) => (
                ACCEPTED,
                Found {
                    width: picture.width,
                    height: picture.height,
                    detail: 0,
                    top_down: picture.top_down,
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
        let last = found;
        match self.fault {
            1 if format == Format::Tga && at(file, 2) == 10 => refusal = VARIANT,
            2 if format == Format::Png && refusal == ACCEPTED && at(file, 28) != 0 => {
                refusal = DAMAGED
            }
            3 => found.top_down = false,
            4 => found.top_down = refusal == ACCEPTED,
            5 => found.detail = 0,
            6 if refusal != ACCEPTED => refusal = DAMAGED,
            7 if refusal == NO_HEADER => refusal = CUT,
            8 if format == Format::Png && refusal == SIZE => refusal = DAMAGED,
            9 => std::mem::swap(&mut found.width, &mut found.height),
            _ => {}
        }
        (refusal, found, last)
    }

    /// idt3_rs_image_decode with faults.c around it. `rgba` is
    /// the 0xa5-filled allocation of driver.c.
    fn decode(&self, format: Format, file: &[u8], last: Found, rgba: &mut [u8]) -> u32 {
        if self.fault == 22 {
            return ACCEPTED;
        }
        let decoded = Picture::open(format, file).and_then(|picture| {
            let size = picture.size();
            picture.decode(&mut rgba[..size])
        });
        if let Err(why) = decoded {
            return match self.fault {
                10 => ACCEPTED,
                11 => DAMAGED,
                _ => code(why).0,
            };
        }
        let size = last.width as usize * last.height as usize * 4;
        for i in (0..size).step_by(4) {
            let red = rgba[i];
            if self.fault == 12 {
                rgba[i] = rgba[i + 2];
                rgba[i + 2] = red;
            }
            if self.fault == 13 && format == Format::Png && at(file, 25) == 0 {
                rgba[i + 3] = 255;
            }
            if self.fault == 14 && format == Format::Png && at(file, 25) == 2 {
                rgba[i + 3] = 255;
            }
            if self.fault == 15 && format == Format::Png && at(file, 25) == 3 {
                rgba[i + 3] = 255;
            }
            if self.fault == 16 && format == Format::Tga {
                rgba[i + 3] = 255;
            }
            if self.fault == 17 && format == Format::Png && at(file, 24) == 16 {
                rgba[i] ^= 1;
            }
            if self.fault == 18 && format == Format::Bmp {
                rgba[i + 1] ^= 1;
            }
            if self.fault == 19 && format == Format::Pcx {
                rgba[i + 2] ^= 1;
            }
        }
        if self.fault == 20 && size > 0 {
            rgba[size - 4] ^= 1;
        }
        let width = last.width as usize;
        if self.fault == 21 && format == Format::Tga && at(file, 17) & 0x20 != 0 && width <= 4096 {
            let height = last.height as usize;
            for row in 0..height / 2 {
                let (top, bottom) = (row * width * 4, (height - 1 - row) * width * 4);
                for k in 0..width * 4 {
                    rgba.swap(top + k, bottom + k);
                }
            }
        }
        ACCEPTED
    }

    /// LoadPicture in tr_image_rust.c, printed as driver.c Load.
    fn load(&mut self, root: &Path, name: &str) {
        self.out.extend_from_slice(format!("{name}: ").as_bytes());
        self.cut_pcx = false;
        let format = match name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "png" => Format::Png,
            "tga" => Format::Tga,
            "pcx" => Format::Pcx,
            _ => Format::Bmp,
        };
        let Ok(file) = std::fs::read(root.join(name)) else {
            // No file: pic NULL, width and height 0.
            self.out.extend_from_slice(b"0x0 no picture\n");
            return;
        };
        let (mut refusal, found, last) = self.open(format, &file);
        let mut rgba = Vec::new();
        if refusal == ACCEPTED {
            // ri.Malloc in driver.c fills new memory with 0xa5.
            rgba = vec![0xa5; found.width as usize * found.height as usize * 4];
            refusal = self.decode(format, &file, last, &mut rgba);
        }
        if refusal != ACCEPTED {
            if let Some(error) = self.report(format, refusal, found.detail, file.len(), &file, name)
            {
                self.out
                    .extend_from_slice(format!("error {ERR_DROP} {error}\n").as_bytes());
                return;
            }
            if self.cut_pcx {
                self.out.push(b'\n');
                return;
            }
            self.out.extend_from_slice(b"0x0 no picture\n");
            return;
        }
        if found.top_down {
            self.printf(
                PRINT_WARNING,
                &format!("WARNING: '{name}' TGA file header declares top-down image, ignoring\n"),
            );
        }
        let mut hash: u64 = 0xcbf29ce484222325;
        for &byte in &rgba {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        self.out.extend_from_slice(
            format!("{}x{} {hash:016x}\n", found.width, found.height).as_bytes(),
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let list = PathBuf::from(args.get(2).expect("usage: drive FAULT LIST"));
    let root = list.parent().unwrap_or(Path::new(".")).to_path_buf();
    let names = std::fs::read_to_string(&list).expect("cannot read the list");
    let mut driver = Driver {
        fault,
        out: Vec::new(),
        cut_pcx: false,
    };
    for name in names.lines() {
        driver.load(&root, name);
    }
    driver.out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&driver.out).unwrap();
}
