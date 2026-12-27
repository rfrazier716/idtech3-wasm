//! Rust arm for the image-jpeg check (E5 re-root): calls
//! rust/formats `image::jpeg` natively, never the binder.
//! The reporting of `tr_image_rust.c` (`R_LoadJPG`: first
//! warning, error with file name, the pixel-count refusal)
//! and the line format of driver.c are mirrored here so both
//! arms print identical lines over the same corpus list.
//! Faults 1-10 mirror faults.c at the start/finish boundary;
//! fault 11 is the does-nothing library from stub.c.
//!
//! usage: drive FAULT LIST     (LIST is a file with one path per line)

use std::io::Write;
use std::path::{Path, PathBuf};

use formats::image::jpeg::{self, Jpeg};

const PRINT_ALL: i32 = 0;
const ERR_DROP: i32 = 1;

struct Report {
    width: u32,
    height: u32,
    warning: String,
    error: String,
}

/// A message as the binder wrote it into `idt3_jpeg_report_t`:
/// cut to fit the 200-byte field with its terminator.
fn put(message: Option<jpeg::Message>) -> String {
    let mut text = message.map(|m| m.to_string()).unwrap_or_default();
    text.truncate(199);
    text
}

struct Driver {
    fault: i32,
    out: Vec<u8>,
}

impl Driver {
    /// ri.Printf as driver.c records it: "[level text] ", cut at
    /// the first newline.
    fn printf(&mut self, level: i32, text: &str) {
        let text = text.split('\n').next().unwrap_or("");
        self.out
            .extend_from_slice(format!("[{level} {text}] ").as_bytes());
    }

    /// ReportJPG in tr_image_rust.c.
    fn report_jpg(&mut self, report: &Report, name: &str) {
        if !report.warning.is_empty() {
            self.printf(PRINT_ALL, &format!("{}\n", report.warning));
        }
        if !report.error.is_empty() {
            self.printf(PRINT_ALL, &format!("Error: {}", report.error));
            self.printf(PRINT_ALL, &format!(", loading file {name}\n"));
        }
    }

    /// idt3_rs_jpeg_start with faults.c around it. Also returns
    /// the size faults.c kept for the finish faults.
    fn start(&self, file: &[u8]) -> (Option<Jpeg>, Report, (u32, u32)) {
        if self.fault == 11 {
            // stub.c: report zeroed, no picture.
            let report = Report {
                width: 0,
                height: 0,
                warning: String::new(),
                error: String::new(),
            };
            return (None, report, (0, 0));
        }
        let started = jpeg::start(file);
        let mut report = Report {
            width: 0,
            height: 0,
            warning: put(started.warning),
            error: String::new(),
        };
        let mut picture = match started.picture {
            Ok(jpeg) => {
                report.width = jpeg.width();
                report.height = jpeg.height();
                Some(jpeg)
            }
            Err(error) => {
                report.error = put(Some(error));
                None
            }
        };
        let kept = (report.width, report.height);
        match self.fault {
            1 => report.warning.clear(),
            2 => std::mem::swap(&mut report.width, &mut report.height),
            3 => report.error.clear(),
            4 if picture.is_some() && !report.warning.is_empty() => picture = None,
            _ => {}
        }
        (picture, report, kept)
    }

    /// idt3_rs_jpeg_finish with faults.c around it. `rgba` is
    /// the 0xa5-filled allocation of driver.c, sized by the
    /// picture itself, not by the (possibly spoiled) report.
    fn finish(&self, picture: Jpeg, file: &[u8], rgba: &mut [u8], kept: (u32, u32)) -> Report {
        let finished = picture.finish(file, rgba);
        let mut report = Report {
            width: 0,
            height: 0,
            warning: put(finished.warning),
            error: put(finished.error),
        };
        let (width, height) = (kept.0 as usize, kept.1 as usize);
        let size = width * height * 4;
        match self.fault {
            5 => report.warning.clear(),
            6 => report.error.clear(),
            7 => rgba[size - 4] ^= 1,
            8 => {
                for i in (0..size).step_by(4) {
                    rgba.swap(i, i + 2);
                }
            }
            9 => rgba[size - width * 4..size].fill(0),
            10 if rgba[1] == 128 => rgba[1] = 127,
            _ => {}
        }
        report
    }

    /// R_LoadJPG in tr_image_rust.c, printed as driver.c Load.
    fn load(&mut self, root: &Path, name: &str) {
        self.out.extend_from_slice(format!("{name}: ").as_bytes());
        let Ok(file) = std::fs::read(root.join(name)) else {
            // No file: pic NULL, width and height -1.
            self.out.extend_from_slice(b"-1x-1 no picture\n");
            return;
        };
        let (picture, report, kept) = self.start(&file);
        self.report_jpg(&report, name);
        let Some(picture) = picture else {
            self.out.extend_from_slice(b"-1x-1 no picture\n");
            return;
        };
        let (width, height) = (report.width, report.height);
        let pixelcount = width.wrapping_mul(height);
        if width == 0
            || height == 0
            || (pixelcount.wrapping_mul(4) / width) / 4 != height
            || pixelcount > 0x1fff_ffff
        {
            // ri.Error(ERR_DROP, ...) longjmps out of driver.c.
            self.out.extend_from_slice(
                format!(
                    "error {ERR_DROP} LoadJPG: {name} has an invalid image format: \
                     {width}x{height}*4={}, components: 3\n",
                    pixelcount.wrapping_mul(4) as i32
                )
                .as_bytes(),
            );
            return;
        }
        // ri.Malloc in driver.c fills new memory with 0xa5.
        let mut rgba = vec![0xa5; kept.0 as usize * kept.1 as usize * 4];
        let report = self.finish(picture, &file, &mut rgba, kept);
        self.report_jpg(&report, name);
        let mut hash: u64 = 0xcbf29ce484222325;
        for &byte in &rgba {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
        }
        self.out
            .extend_from_slice(format!("{width}x{height} {hash:016x}\n").as_bytes());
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
    };
    for name in names.lines() {
        driver.load(&root, name);
    }
    driver.out.extend_from_slice(b"done\n");
    std::io::stdout().write_all(&driver.out).unwrap();
}
