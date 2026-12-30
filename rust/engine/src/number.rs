//! How console text becomes a number and a number becomes text, the way the
//! C library of the reference build (musl, through Emscripten) does it:
//! `atof`, `atoi`, `strtod`'s idea of where a number ends, and `printf`'s
//! `%f` and `%d`. Cvars keep all three of string, float and integer, and
//! guests read each, so these have to agree with the reference bit for bit.
use alloc::format;
use alloc::string::String;

/// `isspace` in the C locale.
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Where the longest number `strtod` would read from `text` ends, and its
/// value. `None` when no number starts there (`strtod` then reads nothing).
fn scan(text: &[u8]) -> Option<(usize, f64)> {
    let mut at = text.iter().take_while(|&&c| is_space(c)).count();
    let negative = match text.get(at) {
        Some(b'-') => {
            at += 1;
            true
        }
        Some(b'+') => {
            at += 1;
            false
        }
        _ => false,
    };
    let rest = &text[at..];
    let signed = |v: f64| if negative { -v } else { v };

    let word = |w: &[u8]| rest.len() >= w.len() && rest[..w.len()].eq_ignore_ascii_case(w);
    if word(b"infinity") {
        return Some((at + 8, signed(f64::INFINITY)));
    }
    if word(b"inf") {
        return Some((at + 3, signed(f64::INFINITY)));
    }
    if word(b"nan") {
        let mut end = 3;
        // nan(chars) is part of the number when the parenthesis closes.
        if rest.get(3) == Some(&b'(') {
            let inner = rest[4..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count();
            if rest.get(4 + inner) == Some(&b')') {
                end = 5 + inner;
            }
        }
        return Some((at + end, signed(f64::NAN)));
    }
    if rest.len() > 2
        && rest[0] == b'0'
        && (rest[1] | 0x20) == b'x'
        && let Some((len, v)) = scan_hex(&rest[2..])
    {
        return Some((at + 2 + len, signed(v)));
    }

    let digits = |from: usize| {
        rest[from..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count()
    };
    let whole = digits(0);
    let mut end = whole;
    let mut fraction = 0;
    if rest.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(rest.get(end), Some(b'e' | b'E')) {
        let mut e = end + 1;
        if matches!(rest.get(e), Some(b'+' | b'-')) {
            e += 1;
        }
        let exp_digits = digits(e);
        if exp_digits > 0 {
            end = e + exp_digits;
        }
    }
    // A decimal number is ASCII; Rust's reading of it rounds correctly, as
    // musl's does.
    let literal = core::str::from_utf8(&rest[..end]).ok()?;
    let literal = literal.strip_suffix('.').unwrap_or(literal);
    let value = if literal.starts_with('.') {
        let mut padded = alloc_string("0");
        padded.push_str(literal);
        padded.parse::<f64>().ok()?
    } else {
        literal.parse::<f64>().ok()?
    };
    Some((at + end, signed(value)))
}

fn alloc_string(s: &str) -> String {
    String::from(s)
}

/// A hexadecimal float after its `0x`: digits, a point, a `p` exponent.
fn scan_hex(text: &[u8]) -> Option<(usize, f64)> {
    let hex = |c: &u8| c.is_ascii_hexdigit();
    let whole = text.iter().take_while(|c| hex(c)).count();
    let mut end = whole;
    let mut fraction = 0;
    if text.get(end) == Some(&b'.') {
        fraction = text[end + 1..].iter().take_while(|c| hex(c)).count();
        if whole + fraction > 0 {
            end += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return None;
    }
    let mut value = 0f64;
    let mut scale = 0i32;
    for &c in &text[..whole] {
        value = value * 16.0 + f64::from((c as char).to_digit(16)?);
    }
    let fraction_digits = if fraction > 0 {
        &text[whole + 1..whole + 1 + fraction]
    } else {
        &[]
    };
    for &c in fraction_digits {
        value = value * 16.0 + f64::from((c as char).to_digit(16)?);
        scale -= 4;
    }
    if matches!(text.get(end), Some(b'p' | b'P')) {
        let mut e = end + 1;
        let negative = text.get(e) == Some(&b'-');
        if matches!(text.get(e), Some(b'+' | b'-')) {
            e += 1;
        }
        let n = text[e..].iter().take_while(|c| c.is_ascii_digit()).count();
        if n > 0 {
            let exp: i32 = text[e..e + n].iter().fold(0i32, |a, &c| {
                a.saturating_mul(10).saturating_add(i32::from(c - b'0'))
            });
            scale = scale.saturating_add(if negative { -exp } else { exp });
            end = e + n;
        }
    }
    Some((end, value * pow2(scale)))
}

fn pow2(n: i32) -> f64 {
    let mut v = 1f64;
    let step = if n < 0 { 0.5 } else { 2.0 };
    for _ in 0..n.unsigned_abs().min(2200) {
        v *= step;
    }
    v
}

/// `atof`: the leading number of `text`, 0 when there is none.
pub fn atof(text: &[u8]) -> f64 {
    scan(text).map_or(0.0, |(_, v)| v)
}

/// `atoi` as musl writes it: decimal digits after spaces and a sign, the
/// sum kept in an `int` that wraps.
pub fn atoi(text: &[u8]) -> i32 {
    let mut at = text.iter().take_while(|&&c| is_space(c)).count();
    let negative = match text.get(at) {
        Some(b'-') => {
            at += 1;
            true
        }
        Some(b'+') => {
            at += 1;
            false
        }
        _ => false,
    };
    // musl counts down so that INT_MIN fits.
    let mut n = 0i32;
    for &c in text[at..].iter().take_while(|c| c.is_ascii_digit()) {
        n = n.wrapping_mul(10).wrapping_sub(i32::from(c - b'0'));
    }
    if negative { n } else { n.wrapping_neg() }
}

/// `Q_isanumber`: the whole non-empty text is one number.
pub fn is_number(text: &[u8]) -> bool {
    !text.is_empty() && scan(text).is_some_and(|(end, _)| end == text.len())
}

/// `(int)f`, which the reference compiles to a saturating conversion.
pub fn truncate(f: f32) -> i32 {
    f as i32
}

/// `Q_isintegral`: `(int)f == f`.
pub fn is_integral(f: f32) -> bool {
    truncate(f) as f32 == f
}

/// `printf("%f", f)`.
pub fn fixed(f: f64) -> String {
    if f.is_nan() {
        return String::from(if f.is_sign_negative() { "-nan" } else { "nan" });
    }
    if f.is_infinite() {
        return String::from(if f < 0.0 { "-inf" } else { "inf" });
    }
    format!("{f:.6}")
}

/// The text `Cvar_SetValue` gives a number: `%i` when `value == (int)value`,
/// `%f` otherwise.
pub fn value_text(value: f32) -> String {
    if is_integral(value) {
        format!("{}", truncate(value))
    } else {
        fixed(f64::from(value))
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    #[test]
    fn atof_reads_the_leading_number() {
        assert_eq!(atof(b"1.5abc"), 1.5);
        assert_eq!(atof(b"  -2e3x"), -2000.0);
        assert_eq!(atof(b"."), 0.0);
        assert_eq!(atof(b"5."), 5.0);
        assert_eq!(atof(b".25"), 0.25);
        assert_eq!(atof(b"1e"), 1.0);
        assert_eq!(atof(b"abc"), 0.0);
        assert_eq!(atof(b"0x10"), 16.0);
        assert_eq!(atof(b"0x1p4"), 16.0);
        assert!(atof(b"inf").is_infinite());
        assert!(atof(b"nan").is_nan());
        assert_eq!(atof(b"0x"), 0.0);
    }

    #[test]
    fn atoi_wraps_like_musl() {
        assert_eq!(atoi(b"42"), 42);
        assert_eq!(atoi(b" -7z"), -7);
        assert_eq!(atoi(b"1.9"), 1);
        assert_eq!(atoi(b"-2147483648"), i32::MIN);
        assert_eq!(atoi(b"2147483648"), i32::MIN);
        assert_eq!(atoi(b"0x10"), 0);
        assert_eq!(atoi(b""), 0);
    }

    #[test]
    fn whole_text_numbers() {
        assert!(is_number(b"1"));
        assert!(is_number(b"-1.5e2"));
        assert!(is_number(b" 1"));
        assert!(!is_number(b"1 "));
        assert!(!is_number(b""));
        assert!(!is_number(b"x"));
        assert!(is_number(b"5."));
        assert!(!is_number(b"."));
    }

    #[test]
    fn printf_texts() {
        assert_eq!(fixed(0.5), "0.500000");
        assert_eq!(fixed(1.0 / 3.0), "0.333333");
        assert_eq!(value_text(3.0), "3");
        assert_eq!(value_text(-0.25), "-0.250000");
        assert_eq!(fixed(f64::INFINITY), "inf");
    }
}
