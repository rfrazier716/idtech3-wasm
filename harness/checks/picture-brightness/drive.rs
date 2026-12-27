//! Rust arm for the picture-brightness check (E5 re-root):
//! calls rust/render `Brightness` natively. Case generation
//! mirrors driver.c exactly (same fixed grid, same srand/rand
//! sequence the Wasm libc gives, same fills); the cvar clamps
//! the product text applies before asking Rust are applied
//! here too. Each setting prints a hash of every compared
//! byte string, as the C arm does. Faults 1-9 mirror
//! faults.c; fault 10 is the does-nothing library from
//! stub.c (zero ramp, pictures and screenshot untouched).
//!
//! usage: drive FAULT EXTRA

use render::{Brightness, Gamma};

const PIXELS: usize = 256;

fn hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x100000001b3);
    }
    h
}

fn fill(rgba: &mut [u8], salt: i32) {
    for i in 0..PIXELS {
        rgba[i * 4] = i as u8;
        rgba[i * 4 + 1] = (255 - i) as u8;
        rgba[i * 4 + 2] = ((i as i32 * 7 + salt) & 255) as u8;
        rgba[i * 4 + 3] = ((i as i32 * 13 + salt) & 255) as u8;
    }
}

fn setting(fault: i32, gamma: f32, intensity: f32, salt: i32) {
    // The clamps R_SetColorMappings applies to the cvars first.
    let intensity = if intensity <= 1.0 { 1.0 } else { intensity };
    let gamma = if gamma < 0.5 {
        0.5
    } else if gamma > 3.0 {
        3.0
    } else {
        gamma
    };
    let (shown_gamma, shown_intensity) = (gamma, intensity);
    // Faults 1-3 spoil the setting as it is made.
    let (gamma, intensity) = match fault {
        1 => (gamma + 0.01, intensity),
        2 => (gamma, 1.0),
        3 => (1.0, intensity),
        _ => (gamma, intensity),
    };
    let brightness = Brightness::new(gamma, intensity, |x, y| x.powf(y));
    let mut hashes = Vec::new();
    let mut ramp = if fault == 10 {
        [0u8; 256]
    } else {
        *brightness.ramp()
    };
    if fault == 4 && ramp[200] < 255 {
        ramp[200] += 1;
    }
    hashes.push(hash(&ramp));
    for dev in 0..2 {
        for mip in 0..2 {
            let mut rgba = [0u8; PIXELS * 4];
            fill(&mut rgba, salt);
            if fault != 10 {
                // Fault 6: lift on the wrong pictures. Fault 7:
                // gamma twice or never. Fault 8: last pixel left.
                let mipmapped = (mip == 1) != (fault == 6);
                let display = (dev == 1) != (fault == 7);
                let pixels = if fault == 8 { PIXELS - 1 } else { PIXELS };
                let alpha = rgba[3];
                brightness.picture(
                    &mut rgba[..pixels * 4],
                    mipmapped,
                    if display {
                        Gamma::Display
                    } else {
                        Gamma::Pictures
                    },
                );
                if fault == 9 {
                    rgba[3] = alpha ^ 1; // alpha touched
                }
            }
            hashes.push(hash(&rgba));
        }
    }
    let mut rgba = [0u8; PIXELS * 4];
    fill(&mut rgba, salt);
    if fault != 10 {
        // Fault 5: last byte left alone.
        let count = PIXELS * 4 - 2 - usize::from(fault == 5);
        brightness.screen(&mut rgba[1..1 + count]);
    }
    hashes.push(hash(&rgba));
    print!(
        "{salt} {:08x} {:08x}",
        shown_gamma.to_bits(),
        shown_intensity.to_bits()
    );
    for h in hashes {
        print!(" {h:016x}");
    }
    println!();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let extra: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(0);
    let gammas = [
        -1.0, 0.0, 0.3, 0.5, 0.7, 0.8, 1.0, 1.1, 1.2, 1.3, 1.5, 1.6, 1.7, 2.0, 2.2, 2.5, 2.8, 3.0,
        3.5, 9.0,
    ];
    let intensities = [
        -2.0, 0.0, 0.5, 1.0, 1.1, 1.25, 1.3, 1.5, 1.7, 2.0, 2.5, 3.0, 4.0, 300.0,
    ];
    let mut salt = 0;
    for &gamma in &gammas {
        for &intensity in &intensities {
            setting(fault, gamma, intensity, salt);
            salt += 1;
        }
    }
    // srand(1337) and rand() as the Wasm libc (musl) writes them.
    let mut seed: u64 = 1337 - 1;
    let mut rand = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        (seed >> 33) as i32
    };
    for _ in 0..extra {
        let gamma = 0.4 + 2.7 * rand() as f32 / 2147483647.0;
        let intensity = 0.8 + 3.0 * rand() as f32 / 2147483647.0;
        setting(fault, gamma, intensity, salt);
        salt += 1;
    }
    println!("{} cases", salt * 6);
    println!("settings: {salt}");
    println!("done");
}
