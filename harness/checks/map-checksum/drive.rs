//! Rust arm for the map-checksum check (E5 re-root): calls
//! rust/vfs `block_checksum` natively. Case generation mirrors
//! driver.c exactly (same LCG, same fills, same seen counters)
//! so both arms print identical lines. Faults 1-5 mirror
//! faults.c; fault 6 is the does-nothing library from stub.c.
//!
//! usage: drive FAULT CASES [map.bsp ...]

fn checksum(fault: i32, data: &[u8]) -> u32 {
    match fault {
        6 => 0,
        // Bytes after the last whole word lost.
        1 => vfs::block_checksum(data[..data.len() & !3].iter().copied()),
        // First byte skipped.
        2 if !data.is_empty() => vfs::block_checksum(data[1..].iter().copied()),
        // Empty input not special.
        3 if data.is_empty() => vfs::block_checksum([0u8].into_iter()),
        // Words read big-endian.
        4 if data.len() >= 4 => {
            let mut copy = data.to_vec();
            for word in copy.chunks_exact_mut(4) {
                word.reverse();
            }
            vfs::block_checksum(copy.into_iter())
        }
        _ => {
            let r = vfs::block_checksum(data.iter().copied());
            // Length not given its own padding block.
            if fault == 5 && data.len() % 64 >= 56 {
                r ^ 1
            } else {
                r
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(3000);
    let big = 4usize << 20;
    let mut state: u64 = 0x9e3779b97f4a7c15;
    let mut next32 = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    let mut buf = vec![0u8; big];
    let mut seen = [0i32; 3];
    // Every length up to a few blocks, in three patterns.
    for length in 0..=300usize {
        for pattern in 0..3 {
            for byte in &mut buf[..length] {
                *byte = match pattern {
                    0 => 0,
                    1 => 0xff,
                    _ => next32() as u8,
                };
            }
            println!(
                "n {length} {pattern} {:08x}",
                checksum(fault, &buf[..length])
            );
        }
        seen[if length % 64 == 0 {
            2
        } else if length % 64 < 56 {
            0
        } else {
            1
        }] += 1;
    }
    // Random lengths, and once a big buffer like a map file.
    for c in 0..cases {
        let length = if c == 0 {
            big
        } else {
            (next32() % if c % 10 == 0 { 1 << 20 } else { 5000 }) as usize
        };
        for byte in &mut buf[..length] {
            *byte = next32() as u8;
        }
        println!("r {c} {length} {:08x}", checksum(fault, &buf[..length]));
    }
    // The maps of the pack.
    for path in &args[3.min(args.len())..] {
        let data = std::fs::read(path).unwrap_or_else(|_| {
            println!("missing {path}");
            std::process::exit(1);
        });
        let name = path.rsplit('/').next().unwrap_or(path);
        println!("map {name} {} {:08x}", data.len(), checksum(fault, &data));
    }
    println!("seen: {} {} {}", seen[0], seen[1], seen[2]);
    println!("done");
}
