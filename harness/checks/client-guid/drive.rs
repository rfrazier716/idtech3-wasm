//! Rust arm for the client-guid check (E5 re-root): calls rust/vfs
//! `md5_hex` natively, the way CL_UpdateGUID asks for it (an empty or
//! missing prefix counts as none). Case generation mirrors driver.c
//! exactly (same LCG, same lengths and prefixes) so both arms print
//! identical lines. Faults 1-5 mirror faults.c; fault 6 is the
//! does-nothing library from stub.c (an empty digest).
//!
//! usage: drive FAULT CASES

use std::io::{BufWriter, Write};

struct Rng {
    state: u64,
}

impl Rng {
    fn next32(&mut self) -> u32 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 33) as u32
    }
}

const PREFIXES: [Option<&[u8]>; 4] = [
    None,
    Some(b""),
    Some(b"127.0.0.1:27960"),
    Some(b"a much longer server address string that fills more than one block of the hash, 0123456789"),
];

fn guid(fault: i32, data: &[u8], prefix: Option<&[u8]>) -> String {
    if fault == 6 {
        return String::new(); // stub.c: out[0] = 0
    }
    let mut prefix: &[u8] = match prefix {
        Some(p) if !p.is_empty() => p,
        _ => b"",
    };
    let mut data = data;
    if fault == 1 {
        prefix = b""; // prefix ignored
    }
    if fault == 3 && data.len() > 1 {
        data = &data[..data.len() - 1]; // last byte lost
    }
    let mut hex: [u8; 32] = if fault == 4 && !prefix.is_empty() {
        // prefix after the data
        vfs::md5_hex(data.iter().chain(prefix).copied())
    } else {
        vfs::md5_hex(prefix.iter().chain(data).copied())
    };
    if fault == 2 {
        hex.make_ascii_lowercase(); // lower case digits
    }
    if fault == 5 && (data.len() + prefix.len()) % 64 >= 56 {
        hex[31] ^= 1; // length not given its own block
    }
    String::from_utf8(hex.to_vec()).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(300);
    let mut rng = Rng {
        state: 0x9e37_79b9_7f4a_7c15,
    };
    let mut out = BufWriter::with_capacity(1 << 20, std::io::stdout().lock());
    let mut buf = vec![0u8; 4096];
    // Every length up to a few blocks (an empty file has no identity), every prefix.
    for length in 1..=300usize {
        for (p, prefix) in PREFIXES.iter().enumerate() {
            for byte in &mut buf[..length] {
                *byte = rng.next32() as u8;
            }
            writeln!(out, "n {length} {p} {}", guid(fault, &buf[..length], *prefix)).unwrap();
        }
    }
    // Key files as the client has them: 2048 bytes.
    for c in 0..cases {
        let prefix = PREFIXES[(c % 4) as usize];
        for byte in &mut buf[..2048] {
            *byte = rng.next32() as u8;
        }
        writeln!(out, "key {c} {}", guid(fault, &buf[..2048], prefix)).unwrap();
    }
    writeln!(out, "done").unwrap();
}
