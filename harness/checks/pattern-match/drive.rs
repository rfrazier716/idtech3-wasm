//! Rust arm for the pattern-match check (E5 re-root): calls
//! rust/vfs `matches_name` and `path_matches` natively. Case
//! generation mirrors driver.c exactly (same LCG, same fixed
//! list, same grown patterns) so both arms print identical
//! lines. Faults 1-6 mirror faults.c; fault 7 is the
//! does-nothing library from stub.c.
//!
//! usage: drive FAULT CASES

struct Gen {
    seed: u32,
}

impl Gen {
    fn next(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(1103515245).wrapping_add(12345);
        self.seed >> 8
    }

    fn chars(&mut self, n: i32, pattern: bool) -> Vec<u8> {
        const LETTERS: &[u8] = b"aAbBcCxX0.-_[]!";
        const SEPS: &[u8] = b"/\\:";
        let mut out = Vec::new();
        for _ in 0..n {
            let r = self.next() % 30;
            if r < 3 {
                out.push(SEPS[(self.next() % 3) as usize]);
            } else if r == 3 {
                out.push((0x80 + self.next() % 127) as u8);
            } else if pattern && r < 7 {
                out.push(b'*');
            } else if pattern && r < 10 {
                out.push(b'?');
            } else if pattern && r < 12 {
                out.push(b'[');
                out.push(LETTERS[(self.next() % 5) as usize]);
                out.push(b'-');
                out.push(LETTERS[(self.next() % 5) as usize]);
                out.push(b']');
            } else if pattern && r == 12 {
                out.push(b'[');
                out.push(b'[');
            } else if pattern && r == 13 {
                out.push(b']');
            } else {
                let count = if pattern { LETTERS.len() } else { 10 };
                out.push(LETTERS[(self.next() as usize) % count]);
            }
        }
        out
    }

    fn len(&mut self) -> i32 {
        match self.next() % 6 {
            0 => 0,
            1 => 55 + (self.next() % 25) as i32,
            _ => 1 + (self.next() % 10) as i32,
        }
    }
}

fn answer(fault: i32, pattern: &[u8], text: &[u8], path: bool) -> i32 {
    if fault == 7 {
        return 0;
    }
    // Faults 1 and 2 read paths like names and names like paths.
    let path = match fault {
        1 => false,
        2 => true,
        _ => path,
    };
    let mut r = if path {
        vfs::path_matches(pattern, text)
    } else {
        vfs::matches_name(pattern, text)
    };
    if fault == 3 && text.len() > 60 {
        r = !r;
    }
    if fault == 4 && pattern.contains(&b'[') {
        r = false;
    }
    if fault == 5 && r && text.contains(&b'-') {
        r = false;
    }
    if fault == 6 && text.is_empty() {
        r = false;
    }
    i32::from(r)
}

fn show(fault: i32, filter: &[u8], name: &[u8]) {
    // The C side reads C strings: a grown pattern can hold a zero
    // byte (from an empty name), and everything after it is unseen.
    let filter = &filter[..filter.iter().position(|&b| b == 0).unwrap_or(filter.len())];
    println!(
        "{} {}",
        answer(fault, filter, name, false),
        answer(fault, filter, name, true)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let cases: i32 = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(20000);
    let fixed: &[(&[u8], &[u8])] = &[
        (b"", b""),
        (b"*", b""),
        (b"?", b""),
        (b"[a]", b""),
        (b"[a-c]", b"b"),
        (b"[a-c]x", b"bx"),
        (b"cl_*", b"CL_maxpackets"),
        (b"*.bsp", b"maps/oa_dm6.bsp"),
        (b"maps\\*", b"maps/x"),
        (b"a:b", b"a/b"),
        (b"[[a]", b"a"),
        (b"[[", b"["),
        (b"[a-]", b"-"),
        (b"[a-]]", b"b]"),
        (b"[]]", b"]"),
        (b"[]", b""),
        (b"[a", b"a"),
        (b"*a*b", b"xaxb"),
        (b"*aab", b"aacaa"),
        (b"a?", b"a"),
        (b"?a", b"ba"),
        (b"*?*", b""),
        (b"**", b""),
        (b"[\x80-a]", b""),
    ];
    for (filter, name) in fixed {
        show(fault, filter, name);
    }
    let mut g = Gen { seed: 1 };
    for _ in 0..cases {
        let name_len = g.len();
        let name = g.chars(name_len, false);
        let filter = if g.next() % 2 == 1 {
            // A pattern grown from the name.
            let mut p: Vec<u8> = Vec::new();
            for &byte in &name {
                if p.len() >= 400 {
                    break;
                }
                let r = g.next() % 12;
                if r == 0 {
                    p.push(b'?');
                } else if r == 1 {
                    p.push(b'*');
                } else if r == 2 {
                    p.extend(g.chars(1, true));
                } else if r == 3 && g.next() % 20 == 0 {
                    break;
                } else {
                    p.push(byte);
                }
            }
            if g.next() % 3 == 0 {
                p.push(b'*');
            }
            if g.next() % 6 == 0 {
                p.push(b'[');
                p.push(name.first().copied().unwrap_or(0));
                p.push(b'-');
                p.push(b'z');
                p.push(b']');
            }
            p
        } else {
            let filter_len = g.len();
            g.chars(filter_len, true)
        };
        show(fault, &filter, &name);
    }
    println!("done");
}
