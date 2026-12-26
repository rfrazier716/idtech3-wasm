//! Rust arm for the texture-size check (E5 re-root): calls
//! rust/render `next_power_of_two` natively, never the
//! binder. Case generation mirrors driver.c exactly (same
//! LCG, same branches, same seen counters) so both arms
//! print identical lines. Faults 1-6 mirror faults.c; fault
//! 7 is the does-nothing library from stub.c.
//!
//! usage: drive FAULT CASES

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(100000);
    let mut state: u64 = 0x1234567;
    let mut next32 = move || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    let (mut below, mut exact, mut between, mut big, mut top) = (0, 0, 0, 0, 0);
    for c in 0..cases {
        let k = next32();
        let mut size: i32 = if c < 40 {
            c - 8
        } else if k % 7 == 0 {
            1 << (next32() % 31)
        } else if k % 7 == 1 {
            (1 << (next32() % 31)) + ((next32() % 3) as i32 - 1)
        } else if k % 7 == 2 {
            -((next32() % 1000) as i32)
        } else if k % 7 == 3 {
            (next32() % (1u32 << 30)) as i32 + 1
        } else {
            (next32() % 5000) as i32
        };
        if size > (1 << 30) {
            size = 1 << 30;
        }
        if size < 1 {
            below += 1;
        } else if size & (size - 1) == 0 {
            exact += 1;
        } else {
            between += 1;
        }
        if size > 65536 {
            big += 1;
        }
        if size > (1 << 29) {
            top += 1;
        }
        let mut input = size;
        if fault == 1 {
            input += 1;
        }
        let mut r = if fault == 7 {
            0
        } else {
            render::next_power_of_two(input)
        };
        if fault == 2 && input > 1 && input & (input - 1) == 0 {
            r <<= 1;
        }
        if fault == 3 && input < 1 {
            r = 0;
        }
        if fault == 4 && input > 4096 {
            r = 4096;
        }
        if fault == 5 && input > 1 {
            r = input;
        }
        if fault == 6 && input > 1 && input & (input - 1) != 0 {
            r >>= 1;
        }
        println!("{c} {size} {r}");
    }
    println!("seen: below one, exact, between, huge, above 2^29: {below} {exact} {between} {big} {top}");
    println!("done");
}
