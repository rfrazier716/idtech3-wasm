//! Rust arm for the overbright check (E5 re-root): calls
//! rust/render `Overbright::bytes` and `Overbright::floats`
//! natively. Case generation mirrors driver.c exactly (same
//! levels, same LCG, in-place cases included) so both arms
//! print identical lines. The step is the one the product
//! text passes: r_mapOverBrightBits minus tr.overbrightBits,
//! which driver.c sets to the case's shift. Faults 1-7 mirror
//! faults.c; fault 8 is the does-nothing library from stub.c
//! (the output is left as the input).
//!
//! usage: drive FAULT EXTRA

fn bytes(fault: i32, input: [u8; 4], shift: i32) -> [u8; 4] {
    if fault == 8 {
        return input;
    }
    if fault == 1 {
        // Saturate to white instead of keeping the hue.
        let mut out = input;
        for c in 0..3 {
            let v = (input[c] as i32).wrapping_shl(shift as u32);
            out[c] = if v > 255 { 255 } else { v as u8 };
        }
        return out;
    }
    // Fault 2: one bit short.
    let shift = if fault == 2 && shift > 0 {
        shift - 1
    } else {
        shift
    };
    let mut out = render::Overbright::new(shift).bytes(input);
    if fault == 3 {
        out[3] = 255; // alpha not kept
    }
    if fault == 4 && shift < 0 {
        out[0] ^= 1; // negative step differs
    }
    out
}

fn floats(fault: i32, input: [f32; 4], shift: i32) -> [f32; 4] {
    if fault == 8 {
        return input;
    }
    if fault == 5 {
        // Normalised by the red channel only.
        let scale = (1i32.wrapping_shl(shift as u32)) as f32 / 255.0;
        let r = input[0] * scale;
        if r > 1.0 {
            return [1.0, input[1] * scale / r, input[2] * scale / r, input[3]];
        }
    }
    let mut out = render::Overbright::new(shift).floats(input);
    if fault == 6 {
        out[3] = 0.0; // alpha not kept
    }
    if fault == 7 && input[1] * (1i32.wrapping_shl(shift as u32)) as f32 / 255.0 > 1.0 {
        out[1] *= 0.99;
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let extra: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let levels = [0, 1, 2, 63, 64, 100, 127, 128, 129, 200, 254, 255];
    let n = levels.len();
    let mut seed: u32 = 1;
    let mut next = move || {
        seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
        ((seed >> 16) & 0x7fff) as i32
    };
    let mut cases = 0;
    for shift in -2..=3 {
        for r in 0..256 {
            for j in 0..n {
                for k in (0..n).step_by(3) {
                    let input = [
                        r as u8,
                        levels[j] as u8,
                        levels[k] as u8,
                        levels[(j + k) % n] as u8,
                    ];
                    for (mark, out) in [
                        ('b', bytes(fault, input, shift)),
                        ('B', bytes(fault, input, shift)),
                    ] {
                        cases += 1;
                        println!(
                            "{mark} {} {} {} {} {shift} {} {} {} {}",
                            input[0], input[1], input[2], input[3], out[0], out[1], out[2], out[3]
                        );
                    }
                }
            }
        }
        let float_case = |input: [f32; 4], cases: &mut i32| {
            for mark in ['f', 'F'] {
                let out = floats(fault, input, shift);
                *cases += 1;
                println!(
                    "{mark} {:08x} {:08x} {:08x} {:08x} {shift} {:08x} {:08x} {:08x} {:08x}",
                    input[0].to_bits(),
                    input[1].to_bits(),
                    input[2].to_bits(),
                    input[3].to_bits(),
                    out[0].to_bits(),
                    out[1].to_bits(),
                    out[2].to_bits(),
                    out[3].to_bits()
                );
            }
        };
        for i in 0..n {
            for j in 0..n {
                for k in 0..n {
                    float_case(
                        [
                            levels[i] as f32,
                            levels[j] as f32 * 0.5,
                            levels[k] as f32 * 1.5,
                            i as f32 * 7.0,
                        ],
                        &mut cases,
                    );
                }
            }
        }
        for _ in 0..extra {
            let input = [
                next() as f32 / 128.0,
                next() as f32 / 64.0,
                next() as f32 / 32.0,
                next() as f32 / 100.0,
            ];
            float_case(input, &mut cases);
        }
    }
    println!("{cases} cases");
    println!("done");
}
