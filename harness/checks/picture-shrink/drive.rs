//! Rust arm for the picture-shrink check (E5 re-root): calls
//! rust/render `Halver::halve` and `stretch` natively, the halver
//! built with the platform `powf` as the C side calls it. Case
//! generation mirrors driver.c exactly (same LCG, same grid,
//! same patterns, same seen counters) so both arms print
//! identical lines, every buffer byte in base64. Faults 1-7
//! mirror faults.c; fault 8 is the answers-nothing library from
//! stub.c.
//!
//! usage: drive FAULT EXTRA

use std::io::{BufWriter, Write};

fn platform_pow(x: f32, y: f32) -> f32 {
    // The platform's, as R_MipMapsRGB calls it.
    x.powf(y)
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> i32 {
        self.0 = self.0.wrapping_mul(1103515245).wrapping_add(12345);
        ((self.0 >> 16) & 0x7fff) as i32
    }
}

fn fill(rng: &mut Rng, bytes: usize, pattern: i32) -> Vec<u8> {
    let mut rgba = vec![0u8; bytes];
    for (i, byte) in rgba.iter_mut().enumerate() {
        *byte = match pattern {
            0 => (rng.next() & 255) as u8,
            1 => 0,
            2 => 255,
            3 => {
                if (i / 4) & 1 != 0 {
                    255
                } else {
                    0
                }
            } // checkerboard columns
            4 => {
                if i & 3 == 2 {
                    255
                } else if i & 3 == 3 {
                    i as u8
                } else {
                    128
                }
            } // flat normals
            _ => ((i as i32 * 37 + pattern) & 255) as u8,
        };
    }
    rgba
}

fn print_buffer(out: &mut impl Write, rgba: &[u8]) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = Vec::with_capacity((rgba.len() + 2) / 3 * 4);
    for chunk in rgba.chunks(3) {
        let mut v = u32::from(chunk[0]) << 16;
        if chunk.len() > 1 {
            v |= u32::from(chunk[1]) << 8;
        }
        if chunk.len() > 2 {
            v |= u32::from(chunk[2]);
        }
        encoded.push(TABLE[((v >> 18) & 63) as usize]);
        encoded.push(TABLE[((v >> 12) & 63) as usize]);
        encoded.push(if chunk.len() > 1 {
            TABLE[((v >> 6) & 63) as usize]
        } else {
            b'='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(v & 63) as usize]
        } else {
            b'='
        });
    }
    out.write_all(b" ").unwrap();
    out.write_all(&encoded).unwrap();
    out.write_all(b"\n").unwrap();
}

struct Drive {
    fault: i32,
    halver: render::Halver<fn(f32, f32) -> f32>,
    cases: i32,
    seen: [i32; 4],
}

impl Drive {
    fn halve(&mut self, src: &[u8], w: usize, h: usize, content: i32) -> Vec<u8> {
        let mut rgba = src.to_vec();
        if self.fault == 8 {
            return rgba; // the answers-nothing library
        }
        let mut content = content;
        if self.fault == 1 && content == 0 {
            content = 1; // colour halved as a normal map
        }
        if self.fault == 2 && content == 2 {
            content = 1; // swizzle ignored
        }
        let mut width = w;
        if self.fault == 3 && width > 1 {
            width &= !1; // odd-width row drift lost
        }
        if !(self.fault == 4 && (w == 1 || h == 1)) {
            // thin pictures left alone under fault 4
            let content = match content {
                0 => render::Content::Colour,
                n => render::Content::Normal {
                    alpha_first: n == 2,
                },
            };
            self.halver
                .halve(&mut rgba[..4 * width * h], width, h, content);
        }
        if self.fault == 5 && content == 0 {
            rgba[3] ^= 1; // alpha of the first pixel off
        }
        rgba
    }

    fn halving(&mut self, rng: &mut Rng, out: &mut impl Write, w: usize, h: usize, pattern: i32) {
        let src = fill(rng, w * h * 4, pattern);
        let rgba = self.halve(&src, w, h, 0);
        write!(out, "{} colour {w} {h} {pattern}", self.cases).unwrap();
        self.cases += 1;
        self.seen[0] += 1;
        print_buffer(out, &rgba);
        for swizzle in 0..2 {
            let rgba = self.halve(&src, w, h, swizzle + 1);
            let kind = if swizzle != 0 { "swizzled" } else { "normal" };
            write!(out, "{} {kind} {w} {h} {pattern}", self.cases).unwrap();
            self.cases += 1;
            self.seen[1 + swizzle as usize] += 1;
            print_buffer(out, &rgba);
        }
    }

    fn stretching(
        &mut self,
        rng: &mut Rng,
        out: &mut impl Write,
        fw: usize,
        fh: usize,
        tw: usize,
        th: usize,
        pattern: i32,
    ) {
        let src = fill(rng, fw * fh * 4, pattern);
        let mut rgba = vec![7u8; tw * th * 4];
        if self.fault != 8 {
            let (mut from_w, mut from_h, mut to_h) = (fw, fh, th);
            if self.fault == 6 && to_h > 1 {
                to_h -= 1; // last row not written
            }
            if self.fault == 7 {
                std::mem::swap(&mut from_w, &mut from_h); // sides swapped
            }
            render::stretch(&src, from_w, from_h, &mut rgba[..4 * tw * to_h], tw, to_h);
        }
        write!(out, "{} stretch {fw} {fh} {tw} {th} {pattern}", self.cases).unwrap();
        self.cases += 1;
        self.seen[3] += 1;
        print_buffer(out, &rgba);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let extra: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let mut rng = Rng(1);
    let mut drive = Drive {
        fault,
        halver: render::Halver::new(platform_pow as fn(f32, f32) -> f32),
        cases: 0,
        seen: [0; 4],
    };
    let stdout = std::io::stdout();
    let mut out = BufWriter::with_capacity(1 << 20, stdout.lock());
    let sides = [1usize, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 32, 33, 64];

    for &w in &sides {
        for &h in &sides {
            for p in 0..7 {
                drive.halving(&mut rng, &mut out, w, h, p);
            }
        }
    }
    for &fw in &sides {
        for &fh in &sides {
            // to the next power of two (the ScaleToPower2 use), to
            // the one below, and to half
            let mut tw = 1;
            let mut th = 1;
            while tw < fw {
                tw <<= 1;
            }
            while th < fh {
                th <<= 1;
            }
            for p in 0..3 {
                drive.stretching(&mut rng, &mut out, fw, fh, tw, th, p * 5);
                drive.stretching(
                    &mut rng,
                    &mut out,
                    fw,
                    fh,
                    1.max(tw >> 1),
                    1.max(th >> 1),
                    p * 5,
                );
                drive.stretching(
                    &mut rng,
                    &mut out,
                    fw,
                    fh,
                    1.max(fw / 2),
                    1.max(fh / 2),
                    p * 5,
                );
            }
        }
    }
    for _ in 0..extra {
        let w = (1 + rng.next() % 72) as usize;
        let h = (1 + rng.next() % 72) as usize;
        drive.halving(&mut rng, &mut out, w, h, 0);
        let tw = (1 + rng.next() % 72) as usize;
        let th = (1 + rng.next() % 72) as usize;
        drive.stretching(&mut rng, &mut out, w, h, tw, th, 0);
    }
    writeln!(
        out,
        "seen: colour, normal, swizzled, stretch: {} {} {} {}",
        drive.seen[0], drive.seen[1], drive.seen[2], drive.seen[3]
    )
    .unwrap();
    writeln!(out, "done").unwrap();
}
