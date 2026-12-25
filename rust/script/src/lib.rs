//! The preprocessor script tokenizer behind the `PC_*` host traps.
//!
//! Historically this lived in botlib (`l_precomp.c`, `l_script.c`) because
//! botlib shipped as a standalone library that parsed its own config files.
//! It is not bot behavior: cgame and UI guests call it through traps to
//! parse menu scripts, and botlib's own character, chat, goal, weapon, and
//! weight files are parsed with it internally. It therefore gets its own
//! crate that bots, client, and runtime all consume; it depends on nothing.
//!
//! The trap contract is unchanged. Guests still call `CG_PC_*` / `UI_PC_*`;
//! only the host implementation behind the dispatch moves from C to Rust.
//! File access is an input ([`FileLoader`]), never a filesystem call, so the
//! crate stays `no_std` and the caller decides where bytes come from (VFS in
//! the product, the harness pack in checks).
//!
//! Behavior is pinned differentially against the C tokenizer: token text,
//! type, subtype, numeric values, line, lines crossed, whitespace flag,
//! warning text and order, handle allocation. Internal tokens keep C's
//! quoted string form; [`Token::text`] at this boundary is the guest form,
//! with string quotes stripped exactly as `PC_ReadTokenHandle` strips them.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// Longest token text, matching `MAX_TOKEN` in C.
pub const MAX_TOKEN: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum TokenType {
    String = 1,
    Literal = 2,
    Number = 3,
    Name = 4,
    Punctuation = 5,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub ty: TokenType,
    pub subtype: i32,
    pub int_value: i32,
    pub float_value: f32,
    pub line: i32,
    pub lines_crossed: i32,
    pub whitespace_before: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NotFound {
        filename: String,
    },
    Syntax {
        filename: String,
        line: i32,
        message: String,
    },
    BadHandle {
        handle: i32,
    },
}

pub trait FileLoader {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>>;
}

// ---- internal token: C token_t, string text keeps its quotes ----

#[derive(Clone, Debug)]
struct Tok {
    text: String,
    ty: TokenType,
    subtype: i32,
    int_value: u64,
    float_value: f32,
    line: i32,
    lines_crossed: i32,
    whitespace_before: bool,
}

impl Tok {
    fn blank() -> Tok {
        Tok {
            text: String::new(),
            ty: TokenType::Name,
            subtype: 0,
            int_value: 0,
            float_value: 0.0,
            line: 0,
            lines_crossed: 0,
            whitespace_before: false,
        }
    }
    fn guest(&self) -> Token {
        let mut text = self.text.clone();
        if self.ty == TokenType::String {
            if text.starts_with('"') {
                text.remove(0);
            }
            if text.ends_with('"') && !text.is_empty() {
                text.pop();
            }
        }
        Token {
            text,
            ty: self.ty,
            subtype: self.subtype,
            int_value: self.int_value as i32,
            float_value: self.float_value,
            line: self.line,
            lines_crossed: self.lines_crossed,
            whitespace_before: self.whitespace_before,
        }
    }
}

const PUNCTUATIONS: &[(&str, i32)] = &[
    (">>=", 1),
    ("<<=", 2),
    ("...", 3),
    ("##", 4),
    ("&&", 5),
    ("||", 6),
    (">=", 7),
    ("<=", 8),
    ("==", 9),
    ("!=", 10),
    ("*=", 11),
    ("/=", 12),
    ("%=", 13),
    ("+=", 14),
    ("-=", 15),
    ("++", 16),
    ("--", 17),
    ("&=", 18),
    ("|=", 19),
    ("^=", 20),
    (">>", 21),
    ("<<", 22),
    ("->", 23),
    ("::", 24),
    (".*", 25),
    ("*", 26),
    ("/", 27),
    ("%", 28),
    ("+", 29),
    ("-", 30),
    ("=", 31),
    ("&", 32),
    ("|", 33),
    ("^", 34),
    ("~", 35),
    ("!", 36),
    (">", 37),
    ("<", 38),
    (".", 39),
    (",", 40),
    (";", 41),
    (":", 42),
    ("?", 43),
    ("(", 44),
    (")", 45),
    ("{", 46),
    ("}", 47),
    ("[", 48),
    ("]", 49),
    ("\\", 50),
    ("#", 51),
    ("$", 52),
];

const TT_DECIMAL: i32 = 0x0008;
const TT_HEX: i32 = 0x0100;
const TT_OCTAL: i32 = 0x0200;
const TT_BINARY: i32 = 0x0400;
const TT_FLOAT: i32 = 0x0800;
const TT_INTEGER: i32 = 0x1000;
const TT_LONG: i32 = 0x2000;
const TT_UNSIGNED: i32 = 0x4000;

// ---- lexical layer: one script buffer (l_script.c) ----

struct Script {
    filename: String,
    buf: Vec<u8>,
    pos: usize,
    line: i32,
    lastline: i32,
    lastpos: usize,
    token_available: Option<Tok>,
    last_token: Option<Tok>,
}

impl Script {
    fn new(filename: &str, bytes: &[u8]) -> Script {
        // C buffer is NUL terminated; an embedded NUL ends the script.
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Script {
            filename: filename.to_string(),
            buf: bytes[..end].to_vec(),
            pos: 0,
            line: 1,
            lastline: 1,
            lastpos: 0,
            token_available: None,
            last_token: None,
        }
    }
    fn peek(&self) -> u8 {
        self.buf.get(self.pos).copied().unwrap_or(0)
    }
    fn peek2(&self) -> u8 {
        self.buf.get(self.pos + 1).copied().unwrap_or(0)
    }
    fn at_end(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn read_whitespace(&mut self) -> bool {
        loop {
            while self.peek() <= b' ' {
                if self.peek() == 0 {
                    return false;
                }
                if self.peek() == b'\n' {
                    self.line += 1;
                }
                self.pos += 1;
            }
            if self.peek() == b'/' && self.peek2() == b'/' {
                self.pos += 1;
                loop {
                    self.pos += 1;
                    if self.peek() == 0 {
                        return false;
                    }
                    if self.peek() == b'\n' {
                        break;
                    }
                }
                self.line += 1;
                self.pos += 1;
                if self.peek() == 0 {
                    return false;
                }
                continue;
            }
            if self.peek() == b'/' && self.peek2() == b'*' {
                self.pos += 1;
                loop {
                    self.pos += 1;
                    if self.peek() == 0 {
                        return false;
                    }
                    if self.peek() == b'\n' {
                        self.line += 1;
                    }
                    if self.peek() == b'*' && self.peek2() == b'/' {
                        break;
                    }
                }
                self.pos += 1;
                if self.peek() == 0 {
                    return false;
                }
                self.pos += 1;
                if self.peek() == 0 {
                    return false;
                }
                continue;
            }
            break;
        }
        true
    }

    fn read_escape(&mut self, warnings: &mut Vec<String>) -> u8 {
        self.pos += 1; // backslash
        let c = match self.peek() {
            b'\\' => b'\\',
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 0x0b,
            b'b' => 0x08,
            b'f' => 0x0c,
            b'a' => 0x07,
            b'\'' => b'\'',
            b'"' => b'"',
            b'?' => b'?',
            b'x' => {
                self.pos += 1;
                let mut val: u32 = 0;
                loop {
                    let d = match self.peek() {
                        b @ b'0'..=b'9' => (b - b'0') as u32,
                        b @ b'A'..=b'Z' => (b - b'A' + 10) as u32,
                        b @ b'a'..=b'z' => (b - b'a' + 10) as u32,
                        _ => break,
                    };
                    val = (val << 4).wrapping_add(d);
                    self.pos += 1;
                }
                self.pos -= 1;
                if val > 0xff {
                    warnings.push(self.diag("too large value in escape character"));
                    val = 0xff;
                }
                val as u8
            }
            _ => {
                if !self.peek().is_ascii_digit() {
                    warnings.push(self.diag("unknown escape char"));
                }
                let mut val: u32 = 0;
                while self.peek().is_ascii_digit() {
                    val = val
                        .wrapping_mul(10)
                        .wrapping_add((self.peek() - b'0') as u32);
                    self.pos += 1;
                }
                self.pos -= 1;
                if val > 0xff {
                    warnings.push(self.diag("too large value in escape character"));
                    val = 0xff;
                }
                val as u8
            }
        };
        self.pos += 1;
        c
    }

    fn diag(&self, msg: &str) -> String {
        format!("file {}, line {}: {}\n", self.filename, self.line, msg)
    }

    fn read_string(&mut self, quote: u8, tok: &mut Tok, warnings: &mut Vec<String>) -> bool {
        tok.ty = if quote == b'"' {
            TokenType::String
        } else {
            TokenType::Literal
        };
        let mut out: Vec<u8> = Vec::new();
        out.push(self.peek());
        self.pos += 1;
        loop {
            if out.len() >= MAX_TOKEN - 2 {
                warnings.push(self.diag(&format!("string longer than MAX_TOKEN = {}", MAX_TOKEN)));
                return false;
            }
            if self.peek() == b'\\' {
                let c = self.read_escape(warnings);
                out.push(c);
            } else if self.peek() == quote {
                self.pos += 1;
                let save_pos = self.pos;
                let save_line = self.line;
                if !self.read_whitespace() {
                    self.pos = save_pos;
                    self.line = save_line;
                    break;
                }
                if self.peek() != quote {
                    self.pos = save_pos;
                    self.line = save_line;
                    break;
                }
                self.pos += 1;
            } else {
                if self.peek() == 0 {
                    warnings.push(self.diag("missing trailing quote"));
                    return false;
                }
                if self.peek() == b'\n' {
                    let so_far = String::from_utf8_lossy(&out);
                    warnings.push(self.diag(&format!("newline inside string {}", so_far)));
                    return false;
                }
                out.push(self.peek());
                self.pos += 1;
            }
        }
        out.push(quote);
        tok.subtype = out.len() as i32;
        tok.text = out.iter().map(|&b| b as char).collect();
        true
    }

    fn read_name(&mut self, tok: &mut Tok, warnings: &mut Vec<String>) -> bool {
        tok.ty = TokenType::Name;
        let mut out: Vec<u8> = Vec::new();
        loop {
            out.push(self.peek());
            self.pos += 1;
            if out.len() >= MAX_TOKEN {
                warnings.push(self.diag(&format!("name longer than MAX_TOKEN = {}", MAX_TOKEN)));
                return false;
            }
            let c = self.peek();
            if !(c.is_ascii_alphanumeric() || c == b'_') {
                break;
            }
        }
        tok.subtype = out.len() as i32;
        tok.text = out.iter().map(|&b| b as char).collect();
        true
    }

    fn read_number(&mut self, tok: &mut Tok, warnings: &mut Vec<String>) -> bool {
        tok.ty = TokenType::Number;
        let mut out: Vec<u8> = Vec::new();
        if self.peek() == b'0' && (self.peek2() == b'x' || self.peek2() == b'X') {
            out.push(self.peek());
            self.pos += 1;
            out.push(self.peek());
            self.pos += 1;
            while self.peek().is_ascii_hexdigit() {
                out.push(self.peek());
                self.pos += 1;
                if out.len() >= MAX_TOKEN {
                    warnings.push(self.diag(&format!(
                        "hexadecimal number longer than MAX_TOKEN = {}",
                        MAX_TOKEN
                    )));
                    return false;
                }
            }
            tok.subtype |= TT_HEX;
        } else if self.peek() == b'0' && (self.peek2() == b'b' || self.peek2() == b'B') {
            out.push(self.peek());
            self.pos += 1;
            out.push(self.peek());
            self.pos += 1;
            while self.peek() == b'0' || self.peek() == b'1' {
                out.push(self.peek());
                self.pos += 1;
                if out.len() >= MAX_TOKEN {
                    warnings.push(self.diag(&format!(
                        "binary number longer than MAX_TOKEN = {}",
                        MAX_TOKEN
                    )));
                    return false;
                }
            }
            tok.subtype |= TT_BINARY;
        } else {
            let mut octal = self.peek() == b'0';
            let mut dot = false;
            loop {
                let c = self.peek();
                if c == b'.' {
                    dot = true;
                } else if c == b'8' || c == b'9' {
                    octal = false;
                } else if !c.is_ascii_digit() {
                    break;
                }
                out.push(c);
                self.pos += 1;
                if out.len() >= MAX_TOKEN - 1 {
                    warnings
                        .push(self.diag(&format!("number longer than MAX_TOKEN = {}", MAX_TOKEN)));
                    return false;
                }
            }
            tok.subtype |= if octal { TT_OCTAL } else { TT_DECIMAL };
            if dot {
                tok.subtype |= TT_FLOAT;
            }
        }
        for _ in 0..2 {
            let c = self.peek();
            if (c == b'l' || c == b'L') && tok.subtype & TT_LONG == 0 {
                self.pos += 1;
                tok.subtype |= TT_LONG;
            } else if (c == b'u' || c == b'U') && tok.subtype & (TT_UNSIGNED | TT_FLOAT) == 0 {
                self.pos += 1;
                tok.subtype |= TT_UNSIGNED;
            }
        }
        tok.text = out.iter().map(|&b| b as char).collect();
        let (iv, fv) = number_value(&tok.text, tok.subtype);
        tok.int_value = iv;
        tok.float_value = fv;
        if tok.subtype & TT_FLOAT == 0 {
            tok.subtype |= TT_INTEGER;
        }
        true
    }

    fn read_punctuation(&mut self, tok: &mut Tok) -> bool {
        for (p, n) in PUNCTUATIONS {
            if self.buf[self.pos..].starts_with(p.as_bytes()) {
                tok.text = p.to_string();
                tok.ty = TokenType::Punctuation;
                tok.subtype = *n;
                self.pos += p.len();
                return true;
            }
        }
        false
    }

    fn read_token(&mut self, warnings: &mut Vec<String>) -> Option<Tok> {
        if let Some(t) = self.token_available.take() {
            return Some(t);
        }
        self.lastpos = self.pos;
        self.lastline = self.line;
        let ws_start = self.pos;
        if !self.read_whitespace() {
            return None;
        }
        let mut tok = Tok::blank();
        tok.whitespace_before = self.pos > ws_start;
        tok.line = self.line;
        tok.lines_crossed = self.line - self.lastline;
        let c = self.peek();
        let ok = if c == b'"' {
            self.read_string(b'"', &mut tok, warnings)
        } else if c == b'\'' {
            self.read_string(b'\'', &mut tok, warnings)
        } else if c.is_ascii_digit() || (c == b'.' && self.peek2().is_ascii_digit()) {
            self.read_number(&mut tok, warnings)
        } else if c.is_ascii_alphabetic() || c == b'_' {
            self.read_name(&mut tok, warnings)
        } else if self.read_punctuation(&mut tok) {
            true
        } else {
            warnings.push(self.diag("can't read token"));
            false
        };
        if !ok {
            return None;
        }
        self.last_token = Some(tok.clone());
        Some(tok)
    }
}

fn number_value(s: &str, subtype: i32) -> (u64, f32) {
    let bytes = s.as_bytes();
    if subtype & TT_FLOAT != 0 {
        let mut fv: f32 = 0.0;
        let mut dotfound: u32 = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'.' {
                if dotfound != 0 {
                    return (0, fv); // C returns before setting intvalue
                }
                dotfound = 10;
                i += 1;
            }
            // C reads the terminating NUL here on a trailing dot:
            // (0 - '0') / 10, so "5." is 0.2. Kept exact.
            let digit = bytes.get(i).copied().unwrap_or(0) as i32 - b'0' as i32;
            if dotfound != 0 {
                fv += digit as f32 / dotfound as f32;
                dotfound *= 10;
            } else {
                fv = fv * 10.0 + digit as f32;
            }
            i += 1;
        }
        (fv as u64, fv)
    } else if subtype & TT_DECIMAL != 0 {
        let mut iv: u64 = 0;
        for &b in bytes {
            iv = iv
                .wrapping_mul(10)
                .wrapping_add(b.wrapping_sub(b'0') as u64);
        }
        (iv, iv as f32)
    } else if subtype & TT_HEX != 0 {
        let mut iv: u64 = 0;
        for &b in &bytes[2.min(bytes.len())..] {
            iv <<= 4;
            iv = iv.wrapping_add(match b {
                b'a'..=b'f' => (b - b'a' + 10) as u64,
                b'A'..=b'F' => (b - b'A' + 10) as u64,
                _ => b.wrapping_sub(b'0') as u64,
            });
        }
        (iv, iv as f32)
    } else if subtype & TT_OCTAL != 0 {
        let mut iv: u64 = 0;
        for &b in &bytes[1.min(bytes.len())..] {
            iv = (iv << 3).wrapping_add(b.wrapping_sub(b'0') as u64);
        }
        (iv, iv as f32)
    } else if subtype & TT_BINARY != 0 {
        let mut iv: u64 = 0;
        for &b in &bytes[2.min(bytes.len())..] {
            iv = (iv << 1).wrapping_add(b.wrapping_sub(b'0') as u64);
        }
        (iv, iv as f32)
    } else {
        (0, 0.0)
    }
}

// ---- defines ----

#[derive(Clone, Debug)]
struct Define {
    name: String,
    fixed: bool,
    builtin: i32,
    parms: Vec<Tok>,
    tokens: Vec<Tok>,
}

#[derive(Clone, Debug, Default)]
pub struct GlobalDefines {
    entries: Vec<Define>,
}

impl GlobalDefines {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, define: &str) -> Result<(), Error> {
        match define_from_string(define) {
            Some(d) => {
                self.entries.insert(0, d);
                Ok(())
            }
            None => Err(Error::Syntax {
                filename: "*extern".to_string(),
                line: 1,
                message: format!("invalid define {}", define),
            }),
        }
    }
    pub fn remove(&mut self, name: &str) {
        // C PC_RemoveGlobalDefine frees without unlinking (use-after-free);
        // the observable intent is removal, done correctly here.
        self.entries.retain(|d| d.name != name);
    }
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

fn define_from_string(string: &str) -> Option<Define> {
    let mut src = Source::blank("*extern");
    src.scripts.push(Script::new("*extern", string.as_bytes()));
    if !src.directive_define(&mut NoLoader) {
        return None;
    }
    src.defines.into_iter().next()
}

struct NoLoader;
impl FileLoader for NoLoader {
    fn load(&mut self, _filename: &str) -> Option<Vec<u8>> {
        None
    }
}

struct Indent {
    ty: i32,
    skip: bool,
    script_depth: usize,
}

const INDENT_IF: i32 = 0x0001;
const INDENT_ELSE: i32 = 0x0002;
const INDENT_ELIF: i32 = 0x0004;
const INDENT_IFDEF: i32 = 0x0008;
const INDENT_IFNDEF: i32 = 0x0010;

pub struct Source {
    filename: String,
    include_path: String,
    scripts: Vec<Script>,
    pending: Vec<Tok>, // front is next
    defines: Vec<Define>,
    indents: Vec<Indent>,
    skip: i32,
    warnings: Vec<String>,
    last_token: Option<Tok>,
}

impl Source {
    fn blank(filename: &str) -> Source {
        Source {
            filename: filename.to_string(),
            include_path: String::new(),
            scripts: Vec::new(),
            pending: Vec::new(),
            defines: Vec::new(),
            indents: Vec::new(),
            skip: 0,
            warnings: Vec::new(),
            last_token: None,
        }
    }

    pub fn load(
        loader: &mut dyn FileLoader,
        filename: &str,
        globals: &GlobalDefines,
    ) -> Result<Source, Error> {
        let bytes = loader.load(filename).ok_or_else(|| Error::NotFound {
            filename: filename.to_string(),
        })?;
        Ok(Self::from_bytes(filename, &bytes, globals))
    }

    pub fn from_memory(name: &str, bytes: &[u8], globals: &GlobalDefines) -> Result<Source, Error> {
        Ok(Self::from_bytes(name, bytes, globals))
    }

    fn from_bytes(name: &str, bytes: &[u8], globals: &GlobalDefines) -> Source {
        let mut src = Source::blank(name);
        src.scripts.push(Script::new(name, bytes));
        // C LoadSourceFile adds global defines only; builtin defines are
        // never seeded by any product load path (PC_AddBuiltinDefines has
        // no caller), so __LINE__ etc. stay plain names, as in C.
        for d in &globals.entries {
            src.defines.push(d.clone());
        }
        src
    }

    fn diag(&self, msg: &str) -> String {
        match self.scripts.last() {
            Some(s) => format!("file {}, line {}: {}\n", s.filename, s.line, msg),
            None => format!("file {}, line 0: {}\n", self.filename, msg),
        }
    }
    fn warn(&mut self, msg: &str) {
        let d = self.diag(msg);
        self.warnings.push(d);
    }

    fn find_define(&self, name: &str) -> Option<usize> {
        self.defines.iter().position(|d| d.name == name)
    }

    // PC_ReadSourceToken
    fn read_source_token(&mut self) -> Option<Tok> {
        if !self.pending.is_empty() {
            return Some(self.pending.remove(0));
        }
        loop {
            let top = self.scripts.len() - 1;
            let mut w = Vec::new();
            let tok = self.scripts[top].read_token(&mut w);
            self.warnings.append(&mut w);
            if let Some(t) = tok {
                return Some(t);
            }
            if self.scripts[top].at_end() {
                while self
                    .indents
                    .last()
                    .map(|i| i.script_depth == self.scripts.len())
                    .unwrap_or(false)
                {
                    self.warn("missing #endif");
                    self.pop_indent();
                }
            }
            if self.scripts.len() == 1 {
                return None;
            }
            self.scripts.pop();
        }
    }

    fn unread_source(&mut self, tok: Tok) {
        self.pending.insert(0, tok);
    }

    fn read_line(&mut self) -> Option<Tok> {
        let mut crossline = 0;
        loop {
            let tok = self.read_source_token()?;
            if tok.lines_crossed > crossline {
                self.unread_source(tok);
                return None;
            }
            crossline = 1;
            if tok.text != "\\" {
                return Some(tok);
            }
        }
    }

    fn push_indent(&mut self, ty: i32, skip: bool) {
        if skip {
            self.skip += 1;
        }
        self.indents.push(Indent {
            ty,
            skip,
            script_depth: self.scripts.len(),
        });
    }
    fn pop_indent(&mut self) -> (i32, bool) {
        match self.indents.last() {
            Some(i) if i.script_depth == self.scripts.len() => {
                let i = self.indents.pop().unwrap();
                if i.skip {
                    self.skip -= 1;
                }
                (i.ty, i.skip)
            }
            _ => (0, false),
        }
    }

    // ---- macro expansion ----
    fn read_define_parms(&mut self, define: &Define) -> Option<Vec<Vec<Tok>>> {
        let tok = match self.read_source_token() {
            Some(t) => t,
            None => {
                self.warn(&format!("define {} missing parms", define.name));
                return None;
            }
        };
        if define.parms.len() > 128 {
            self.warn("define with more than 128 parameters");
            return None;
        }
        let mut parms: Vec<Vec<Tok>> = alloc::vec![Vec::new(); define.parms.len()];
        if tok.text != "(" {
            self.unread_source(tok);
            self.warn(&format!("define {} missing parms", define.name));
            return None;
        }
        let mut numparms = 0usize;
        let mut indent = 0i32;
        let mut done = false;
        while !done {
            if numparms >= 128 {
                self.warn(&format!("define {} with too many parms", define.name));
                return None;
            }
            if numparms >= define.parms.len() {
                self.warn(&format!("define {} has too many parms", define.name));
                return None;
            }
            let mut lastcomma = true;
            while !done {
                let token = match self.read_source_token() {
                    Some(t) => t,
                    None => {
                        self.warn(&format!("define {} incomplete", define.name));
                        return None;
                    }
                };
                if token.text == "," && indent <= 0 {
                    if lastcomma {
                        self.warn("too many comma's");
                    }
                    break;
                }
                lastcomma = false;
                if token.text == "(" {
                    indent += 1;
                    continue;
                } else if token.text == ")" {
                    indent -= 1;
                    if indent <= 0 {
                        if parms[define.parms.len() - 1].is_empty() {
                            self.warn("too few define parms");
                        }
                        done = true;
                        break;
                    }
                }
                if numparms < define.parms.len() {
                    parms[numparms].push(token);
                }
            }
            numparms += 1;
        }
        Some(parms)
    }

    fn expand_define(&mut self, deftoken: &Tok, define: &Define) -> Option<Vec<Tok>> {
        if define.builtin != 0 {
            return Some(self.expand_builtin(deftoken, define.builtin));
        }
        let parms = if !define.parms.is_empty() {
            self.read_define_parms(define)?
        } else {
            Vec::new()
        };
        let parm_num = |name: &str| define.parms.iter().position(|p| p.text == name);
        let mut out: Vec<Tok> = Vec::new();
        let mut i = 0;
        while i < define.tokens.len() {
            let dt = &define.tokens[i];
            let pn = if dt.ty == TokenType::Name {
                parm_num(&dt.text)
            } else {
                None
            };
            if let Some(pn) = pn {
                out.extend(parms[pn].iter().cloned());
            } else if dt.text == "#" {
                let next_pn = define.tokens.get(i + 1).and_then(|n| parm_num(&n.text));
                match next_pn {
                    Some(pn) => {
                        i += 1;
                        let mut text = String::from("\"");
                        for t in &parms[pn] {
                            text.push_str(&t.text);
                        }
                        text.push('"');
                        let mut t = Tok::blank();
                        t.ty = TokenType::String;
                        t.text = text;
                        out.push(t);
                    }
                    None => {
                        self.warn("stringizing operator without define parameter");
                    }
                }
            } else {
                out.push(dt.clone());
            }
            i += 1;
        }
        // merge operator
        let mut j = 0;
        while j + 2 < out.len() + 1 && j < out.len() {
            if j + 1 < out.len() && out[j + 1].text == "##" && j + 2 < out.len() {
                let t2 = out[j + 2].clone();
                if !merge_tokens(&mut out[j], &t2) {
                    self.warn(&format!("can't merge {} with {}", out[j].text, t2.text));
                    return None;
                }
                out.remove(j + 1);
                out.remove(j + 1);
                continue;
            }
            j += 1;
        }
        Some(out)
    }

    fn expand_builtin(&mut self, deftoken: &Tok, builtin: i32) -> Vec<Tok> {
        let mut t = Tok::blank();
        match builtin {
            1 => {
                t.text = format!("{}", deftoken.line);
                t.int_value = deftoken.line as u64;
                t.float_value = deftoken.line as f32;
                t.ty = TokenType::Number;
                t.subtype = TT_DECIMAL | TT_INTEGER;
            }
            2 => {
                t.text = self
                    .scripts
                    .last()
                    .map(|s| s.filename.clone())
                    .unwrap_or_default();
                t.ty = TokenType::Name;
                t.subtype = t.text.len() as i32;
            }
            _ => return Vec::new(),
        }
        alloc::vec![t]
    }

    fn expand_into_source(&mut self, deftoken: &Tok, define: &Define) -> bool {
        match self.expand_define(deftoken, define) {
            Some(tokens) if !tokens.is_empty() => {
                let mut rest = core::mem::take(&mut self.pending);
                self.pending = tokens;
                self.pending.append(&mut rest);
                true
            }
            _ => false,
        }
    }

    // ---- directives ----
    #[allow(unused_assignments)]
    fn directive_include(&mut self, loader: &mut dyn FileLoader) -> bool {
        if self.skip > 0 {
            return true;
        }
        let token = match self.read_source_token() {
            Some(t) => t,
            None => {
                self.warn("#include without file name");
                return false;
            }
        };
        if token.lines_crossed > 0 {
            self.warn("#include without file name");
            return false;
        }
        let mut path = String::new();
        let bytes;
        if token.ty == TokenType::String {
            let name = convert_path(&strip_quotes(&token.text));
            match loader.load(&name) {
                Some(b) => {
                    path = name;
                    bytes = b;
                }
                None => {
                    path = format!("{}{}", self.include_path, name);
                    match loader.load(&path) {
                        Some(b) => bytes = b,
                        None => {
                            self.warn(&format!("file {} not found", path));
                            return false;
                        }
                    }
                }
            }
        } else if token.ty == TokenType::Punctuation && token.text.starts_with('<') {
            path = self.include_path.clone();
            let mut last = token.clone();
            while let Some(t) = self.read_source_token() {
                last = t.clone();
                if t.lines_crossed > 0 {
                    self.unread_source(t);
                    break;
                }
                if t.ty == TokenType::Punctuation && t.text.starts_with('>') {
                    break;
                }
                path.push_str(&t.text);
            }
            if !last.text.starts_with('>') {
                self.warn("#include missing trailing >");
            }
            if path.is_empty() {
                self.warn("#include without file name between < >");
                return false;
            }
            path = convert_path(&path);
            match loader.load(&path) {
                Some(b) => bytes = b,
                None => {
                    self.warn(&format!("file {} not found", path));
                    return false;
                }
            }
        } else {
            self.warn("#include without file name");
            return false;
        }
        if self
            .scripts
            .iter()
            .any(|s| s.filename.eq_ignore_ascii_case(&path))
        {
            self.warn(&format!("{} recursively included", path));
            return true;
        }
        self.scripts.push(Script::new(&path, &bytes));
        true
    }

    fn directive_undef(&mut self) -> bool {
        if self.skip > 0 {
            return true;
        }
        let token = match self.read_line() {
            Some(t) => t,
            None => {
                self.warn("undef without name");
                return false;
            }
        };
        if token.ty != TokenType::Name {
            self.unread_source(token.clone());
            self.warn(&format!("expected name, found {}", token.text));
            return false;
        }
        if let Some(idx) = self.find_define(&token.text) {
            if self.defines[idx].fixed {
                self.warn(&format!("can't undef {}", token.text));
            } else {
                self.defines.remove(idx);
            }
        }
        true
    }

    fn directive_define(&mut self, _loader: &mut dyn FileLoader) -> bool {
        if self.skip > 0 {
            return true;
        }
        let token = match self.read_line() {
            Some(t) => t,
            None => {
                self.warn("#define without name");
                return false;
            }
        };
        if token.ty != TokenType::Name {
            self.unread_source(token.clone());
            self.warn(&format!(
                "expected name after #define, found {}",
                token.text
            ));
            return false;
        }
        if let Some(idx) = self.find_define(&token.text) {
            if self.defines[idx].fixed {
                self.warn(&format!("can't redefine {}", token.text));
                return false;
            }
            self.warn(&format!("redefinition of {}", token.text));
            self.unread_source(token.clone());
            if !self.directive_undef() {
                return false;
            }
        }
        let mut define = Define {
            name: token.text.clone(),
            fixed: false,
            builtin: 0,
            parms: Vec::new(),
            tokens: Vec::new(),
        };
        self.defines.insert(0, define.clone());
        let mut token = match self.read_line() {
            Some(t) => t,
            None => return true,
        };
        if !token.whitespace_before && token.text == "(" {
            // parameters, unless immediate )
            let check = self.read_token_internal(&mut NoLoader);
            match check {
                Some(t) if t.text == ")" => {}
                other => {
                    if let Some(t) = other {
                        self.unread_source(t);
                    }
                    loop {
                        let pt = match self.read_line() {
                            Some(t) => t,
                            None => {
                                self.warn("expected define parameter");
                                return false;
                            }
                        };
                        if pt.ty != TokenType::Name {
                            self.warn("invalid define parameter");
                            return false;
                        }
                        if define.parms.iter().any(|p| p.text == pt.text) {
                            self.warn("two the same define parameters");
                            return false;
                        }
                        let mut p = pt;
                        p.whitespace_before = false;
                        p.lines_crossed = 0;
                        define.parms.push(p);
                        let nt = match self.read_line() {
                            Some(t) => t,
                            None => {
                                self.warn("define parameters not terminated");
                                return false;
                            }
                        };
                        if nt.text == ")" {
                            break;
                        }
                        if nt.text != "," {
                            self.warn("define not terminated");
                            return false;
                        }
                    }
                }
            }
            token = match self.read_line() {
                Some(t) => t,
                None => return true,
            };
        }
        loop {
            if token.ty == TokenType::Name && token.text == define.name {
                self.warn("recursive define (removed recursion)");
            } else {
                let mut t = token.clone();
                t.whitespace_before = false;
                t.lines_crossed = 0;
                define.tokens.push(t);
            }
            match self.read_line() {
                Some(t) => token = t,
                None => break,
            }
        }
        if let (Some(first), Some(last)) = (define.tokens.first(), define.tokens.last())
            && (first.text == "##" || last.text == "##")
        {
            self.warn("define with misplaced ##");
            // C leaves the define installed; keep it, report failure.
            self.defines[0] = define;
            return false;
        }
        self.defines[0] = define;
        true
    }

    fn directive_if_def(&mut self, ty: i32) -> bool {
        let token = match self.read_line() {
            Some(t) => t,
            None => {
                self.warn("#ifdef without name");
                return false;
            }
        };
        if token.ty != TokenType::Name {
            self.unread_source(token.clone());
            self.warn(&format!("expected name after #ifdef, found {}", token.text));
            return false;
        }
        let defined = self.find_define(&token.text).is_some();
        let skip = (ty == INDENT_IFDEF) == !defined;
        self.push_indent(ty, skip);
        true
    }

    fn evaluate(&mut self, integer: bool) -> Option<(i64, f32)> {
        let mut token = match self.read_line() {
            Some(t) => t,
            None => {
                self.warn("no value after #if/#elif");
                return None;
            }
        };
        let mut tokens: Vec<Tok> = Vec::new();
        let mut defined = false;
        loop {
            if token.ty == TokenType::Name {
                if defined {
                    defined = false;
                    tokens.push(token.clone());
                } else if token.text == "defined" {
                    defined = true;
                    tokens.push(token.clone());
                } else {
                    match self.find_define(&token.text) {
                        Some(idx) => {
                            let d = self.defines[idx].clone();
                            if !self.expand_into_source(&token, &d) {
                                return None;
                            }
                        }
                        None => {
                            self.warn(&format!("can't evaluate {}, not defined", token.text));
                            return None;
                        }
                    }
                }
            } else if token.ty == TokenType::Number || token.ty == TokenType::Punctuation {
                tokens.push(token.clone());
            } else {
                self.warn(&format!("can't evaluate {}", token.text));
                return None;
            }
            match self.read_line() {
                Some(t) => token = t,
                None => break,
            }
        }
        self.evaluate_tokens(&tokens, integer)
    }

    fn dollar_evaluate(&mut self, integer: bool) -> Option<(i64, f32)> {
        if self.read_source_token().is_none() {
            self.warn("no leading ( after $evalint/$evalfloat");
            return None;
        }
        let mut token = match self.read_source_token() {
            Some(t) => t,
            None => {
                self.warn("nothing to evaluate");
                return None;
            }
        };
        let mut indent = 1i32;
        let mut tokens: Vec<Tok> = Vec::new();
        let mut defined = false;
        loop {
            if token.ty == TokenType::Name {
                if defined {
                    defined = false;
                    tokens.push(token.clone());
                } else if token.text == "defined" {
                    defined = true;
                    tokens.push(token.clone());
                } else {
                    match self.find_define(&token.text) {
                        Some(idx) => {
                            let d = self.defines[idx].clone();
                            if !self.expand_into_source(&token, &d) {
                                return None;
                            }
                        }
                        None => {
                            self.warn(&format!("can't evaluate {}, not defined", token.text));
                            return None;
                        }
                    }
                }
            } else if token.ty == TokenType::Number || token.ty == TokenType::Punctuation {
                if token.text.starts_with('(') {
                    indent += 1;
                } else if token.text.starts_with(')') {
                    indent -= 1;
                }
                if indent <= 0 {
                    break;
                }
                tokens.push(token.clone());
            } else {
                self.warn(&format!("can't evaluate {}", token.text));
                return None;
            }
            match self.read_source_token() {
                Some(t) => token = t,
                None => break,
            }
        }
        self.evaluate_tokens(&tokens, integer)
    }

    fn evaluate_tokens(&mut self, tokens: &[Tok], integer: bool) -> Option<(i64, f32)> {
        #[derive(Clone)]
        struct Val {
            iv: i64,
            fv: f32,
        }
        #[derive(Clone)]
        struct Op {
            op: i32,
            priority: i32,
            parens: i32,
        }
        let mut values: Vec<Val> = Vec::new();
        let mut ops: Vec<Op> = Vec::new();
        let mut parens = 0i32;
        let mut last_was_value = false;
        let mut negative = false;
        let mut i = 0usize;
        while i < tokens.len() {
            let t = &tokens[i];
            match t.ty {
                TokenType::Name => {
                    if last_was_value || negative {
                        self.warn("syntax error in #if/#elif");
                        return None;
                    }
                    if t.text != "defined" {
                        self.warn(&format!("undefined name {} in #if/#elif", t.text));
                        return None;
                    }
                    i += 1;
                    let mut brace = false;
                    if i < tokens.len() && tokens[i].text == "(" {
                        brace = true;
                        i += 1;
                    }
                    if i >= tokens.len() || tokens[i].ty != TokenType::Name {
                        self.warn("defined without name in #if/#elif");
                        return None;
                    }
                    let v = if self.find_define(&tokens[i].text).is_some() {
                        1
                    } else {
                        0
                    };
                    if values.len() >= 64 {
                        self.warn("out of value space");
                        return None;
                    }
                    values.push(Val {
                        iv: v,
                        fv: v as f32,
                    });
                    if brace {
                        i += 1;
                        if i >= tokens.len() || tokens[i].text != ")" {
                            self.warn("defined without ) in #if/#elif");
                            return None;
                        }
                    }
                    last_was_value = true;
                }
                TokenType::Number => {
                    if last_was_value {
                        self.warn("syntax error in #if/#elif");
                        return None;
                    }
                    if values.len() >= 64 {
                        self.warn("out of value space");
                        return None;
                    }
                    let (iv, fv) = if negative {
                        (-(t.int_value as i32 as i64), -t.float_value)
                    } else {
                        (t.int_value as i64, t.float_value)
                    };
                    values.push(Val { iv, fv });
                    last_was_value = true;
                    negative = false;
                }
                TokenType::Punctuation => {
                    if negative {
                        self.warn("misplaced minus sign in #if/#elif");
                        return None;
                    }
                    if t.subtype == 44 {
                        parens += 1;
                        i += 1;
                        continue;
                    }
                    if t.subtype == 45 {
                        parens -= 1;
                        if parens < 0 {
                            self.warn("too many ) in #if/#elsif");
                            return None;
                        }
                        i += 1;
                        continue;
                    }
                    if !integer && matches!(t.subtype, 35 | 28 | 21 | 22 | 32 | 33 | 34) {
                        self.warn(&format!(
                            "illigal operator {} on floating point operands",
                            t.text
                        ));
                        return None;
                    }
                    match t.subtype {
                        36 | 35 => {
                            if last_was_value {
                                self.warn("! or ~ after value in #if/#elif");
                                return None;
                            }
                        }
                        16 | 17 => {
                            self.warn("++ or -- used in #if/#elif");
                            // C does not set error here; operator still added.
                        }
                        30 if !last_was_value => {
                            negative = true;
                            i += 1;
                            continue;
                        }
                        26 | 27 | 28 | 29 | 30 | 5 | 6 | 7 | 8 | 9 | 10 | 37 | 38 | 21 | 22
                        | 32 | 33 | 34 | 42 | 43 => {
                            if !last_was_value {
                                self.warn(&format!(
                                    "operator {} after operator in #if/#elif",
                                    t.text
                                ));
                                return None;
                            }
                        }
                        _ => {
                            self.warn(&format!("invalid operator {} in #if/#elif", t.text));
                            return None;
                        }
                    }
                    if ops.len() >= 64 {
                        self.warn("out of operator space");
                        return None;
                    }
                    ops.push(Op {
                        op: t.subtype,
                        priority: operator_priority(t.subtype),
                        parens,
                    });
                    last_was_value = false;
                }
                _ => {
                    self.warn(&format!("unknown {} in #if/#elif", t.text));
                    return None;
                }
            }
            i += 1;
        }
        if !last_was_value {
            self.warn("trailing operator in #if/#elif");
            return None;
        }
        if parens != 0 {
            self.warn("too many ( in #if/#elif");
            return None;
        }
        let mut quest: Option<(i64, f32)> = None;
        while !ops.is_empty() {
            // choose operator like C: scan, break on deeper/equal-higher
            let mut oi = 0usize;
            let mut vi = 0usize;
            while oi + 1 < ops.len() {
                if ops[oi].parens > ops[oi + 1].parens {
                    break;
                }
                if ops[oi].parens == ops[oi + 1].parens && ops[oi].priority >= ops[oi + 1].priority
                {
                    break;
                }
                if ops[oi].op != 36 && ops[oi].op != 35 {
                    vi += 1;
                }
                if vi >= values.len() {
                    self.warn("mising values in #if/#elif");
                    return None;
                }
                oi += 1;
            }
            if vi >= values.len() {
                self.warn("mising values in #if/#elif");
                return None;
            }
            let op = ops[oi].clone();
            let unary = op.op == 36 || op.op == 35;
            if !unary && vi + 1 >= values.len() && op.op != 43 {
                self.warn("mising values in #if/#elif");
                return None;
            }
            let v2 = if vi + 1 < values.len() {
                values[vi + 1].clone()
            } else {
                values[vi].clone()
            };
            let v1 = &mut values[vi];
            match op.op {
                36 => {
                    v1.iv = (v1.iv == 0) as i64;
                    v1.fv = (v1.fv == 0.0) as i32 as f32;
                }
                35 => v1.iv = !v1.iv,
                26 => {
                    v1.iv = v1.iv.wrapping_mul(v2.iv);
                    v1.fv *= v2.fv;
                }
                27 => {
                    if v2.iv == 0 || v2.fv == 0.0 {
                        self.warn("divide by zero in #if/#elif");
                        return None;
                    }
                    v1.iv /= v2.iv;
                    v1.fv /= v2.fv;
                }
                28 => {
                    if v2.iv == 0 {
                        self.warn("divide by zero in #if/#elif");
                        return None;
                    }
                    v1.iv %= v2.iv;
                }
                29 => {
                    v1.iv = v1.iv.wrapping_add(v2.iv);
                    v1.fv += v2.fv;
                }
                30 => {
                    v1.iv = v1.iv.wrapping_sub(v2.iv);
                    v1.fv -= v2.fv;
                }
                5 => {
                    v1.iv = (v1.iv != 0 && v2.iv != 0) as i64;
                    v1.fv = (v1.fv != 0.0 && v2.fv != 0.0) as i32 as f32;
                }
                6 => {
                    v1.iv = (v1.iv != 0 || v2.iv != 0) as i64;
                    v1.fv = (v1.fv != 0.0 || v2.fv != 0.0) as i32 as f32;
                }
                7 => {
                    v1.iv = (v1.iv >= v2.iv) as i64;
                    v1.fv = (v1.fv >= v2.fv) as i32 as f32;
                }
                8 => {
                    v1.iv = (v1.iv <= v2.iv) as i64;
                    v1.fv = (v1.fv <= v2.fv) as i32 as f32;
                }
                9 => {
                    v1.iv = (v1.iv == v2.iv) as i64;
                    v1.fv = (v1.fv == v2.fv) as i32 as f32;
                }
                10 => {
                    v1.iv = (v1.iv != v2.iv) as i64;
                    v1.fv = (v1.fv != v2.fv) as i32 as f32;
                }
                37 => {
                    v1.iv = (v1.iv > v2.iv) as i64;
                    v1.fv = (v1.fv > v2.fv) as i32 as f32;
                }
                38 => {
                    v1.iv = (v1.iv < v2.iv) as i64;
                    v1.fv = (v1.fv < v2.fv) as i32 as f32;
                }
                21 => v1.iv >>= v2.iv & 63,
                22 => v1.iv <<= v2.iv & 63,
                32 => v1.iv &= v2.iv,
                33 => v1.iv |= v2.iv,
                34 => v1.iv ^= v2.iv,
                42 => match quest.take() {
                    None => {
                        self.warn(": without ? in #if/#elif");
                        return None;
                    }
                    Some((qi, qf)) => {
                        if integer {
                            if qi == 0 {
                                v1.iv = v2.iv;
                            }
                        } else if qf == 0.0 {
                            v1.fv = v2.fv;
                        }
                    }
                },
                43 => {
                    if quest.is_some() {
                        self.warn("? after ? in #if/#elif");
                        return None;
                    }
                    quest = Some((v1.iv, v1.fv));
                }
                _ => {}
            }
            // C removes the second value for every binary
            // operator except `?`, where it removes the
            // condition value itself (l_precomp.c value
            // removal after the operator switch). Keeping the
            // condition shifts every later operand by one:
            // `(0.0/20 < 0 ? 1 : 0.0/20)` then divides the
            // true branch by the false branch's numerator and
            // errors divide-by-zero, which is how the OA
            // penguin item weights (FLW 0.0) failed to load.
            if op.op == 43 {
                values.remove(vi);
            } else if !unary && vi + 1 < values.len() {
                values.remove(vi + 1);
            }
            ops.remove(oi);
        }
        values.first().map(|v| (v.iv, v.fv))
    }

    fn unread_sign(&mut self) {
        let mut t = Tok::blank();
        t.line = self.scripts.last().map(|s| s.line).unwrap_or(0);
        t.text = "-".to_string();
        t.ty = TokenType::Punctuation;
        t.subtype = 30;
        self.unread_source(t);
    }

    fn directive_eval(&mut self, integer: bool, dollar: bool) -> bool {
        let (iv, fv) = match if dollar {
            self.dollar_evaluate(integer)
        } else {
            self.evaluate(integer)
        } {
            Some(v) => v,
            None => return false,
        };
        let mut t = Tok::blank();
        t.line = self.scripts.last().map(|s| s.line).unwrap_or(0);
        t.ty = TokenType::Number;
        if integer {
            t.text = format!("{}", iv.abs());
            t.subtype = TT_INTEGER | TT_LONG | TT_DECIMAL;
            if dollar {
                t.int_value = iv.unsigned_abs();
                t.float_value = t.int_value as f32;
            }
            self.unread_source(t);
            if iv < 0 {
                self.unread_sign();
            }
        } else {
            t.text = format!("{:.2}", fv.abs());
            t.subtype = TT_FLOAT | TT_LONG | TT_DECIMAL;
            if dollar {
                t.float_value = fv.abs();
                t.int_value = t.float_value as u64;
            }
            self.unread_source(t);
            if fv < 0.0 {
                self.unread_sign();
            }
        }
        true
    }

    fn read_directive(&mut self, loader: &mut dyn FileLoader) -> bool {
        let token = match self.read_source_token() {
            Some(t) => t,
            None => {
                self.warn("found # without name");
                return false;
            }
        };
        if token.lines_crossed > 0 {
            self.unread_source(token);
            self.warn("found # at end of line");
            return false;
        }
        if token.ty == TokenType::Name {
            return match token.text.as_str() {
                "if" => match self.evaluate(true) {
                    Some((v, _)) => {
                        self.push_indent(INDENT_IF, v == 0);
                        true
                    }
                    None => false,
                },
                "ifdef" => self.directive_if_def(INDENT_IFDEF),
                "ifndef" => self.directive_if_def(INDENT_IFNDEF),
                "elif" => {
                    let (ty, _) = self.pop_indent();
                    if ty == 0 || ty == INDENT_ELSE {
                        self.warn("misplaced #elif");
                        return false;
                    }
                    match self.evaluate(true) {
                        Some((v, _)) => {
                            self.push_indent(INDENT_ELIF, v == 0);
                            true
                        }
                        None => false,
                    }
                }
                "else" => {
                    let (ty, skip) = self.pop_indent();
                    if ty == 0 {
                        self.warn("misplaced #else");
                        return false;
                    }
                    if ty == INDENT_ELSE {
                        self.warn("#else after #else");
                        return false;
                    }
                    self.push_indent(INDENT_ELSE, !skip);
                    true
                }
                "endif" => {
                    let (ty, _) = self.pop_indent();
                    if ty == 0 {
                        self.warn("misplaced #endif");
                        return false;
                    }
                    true
                }
                "include" => self.directive_include(loader),
                "define" => self.directive_define(loader),
                "undef" => self.directive_undef(),
                "line" => {
                    self.warn("#line directive not supported");
                    false
                }
                "error" => {
                    let t = self.read_source_token();
                    self.warn(&format!(
                        "#error directive: {}",
                        t.map(|t| t.text).unwrap_or_default()
                    ));
                    false
                }
                "pragma" => {
                    self.warn("#pragma directive not supported");
                    while self.read_line().is_some() {}
                    true
                }
                "eval" => self.directive_eval(true, false),
                "evalfloat" => self.directive_eval(false, false),
                _ => {
                    self.warn(&format!("unknown precompiler directive {}", token.text));
                    false
                }
            };
        }
        self.warn(&format!("unknown precompiler directive {}", token.text));
        false
    }

    fn read_dollar_directive(&mut self) -> bool {
        let token = match self.read_source_token() {
            Some(t) => t,
            None => {
                self.warn("found $ without name");
                return false;
            }
        };
        if token.lines_crossed > 0 {
            self.unread_source(token);
            self.warn("found $ at end of line");
            return false;
        }
        if token.ty == TokenType::Name {
            match token.text.as_str() {
                "evalint" => return self.directive_eval(true, true),
                "evalfloat" => return self.directive_eval(false, true),
                _ => {}
            }
        }
        self.unread_source(token.clone());
        self.warn(&format!("unknown precompiler directive {}", token.text));
        false
    }

    // PC_ReadToken
    fn read_token_internal(&mut self, loader: &mut dyn FileLoader) -> Option<Tok> {
        loop {
            let mut token = self.read_source_token()?;
            if token.ty == TokenType::Punctuation && token.text.starts_with('#') {
                if !self.read_directive(loader) {
                    return None;
                }
                continue;
            }
            if token.ty == TokenType::Punctuation && token.text.starts_with('$') {
                if !self.read_dollar_directive() {
                    return None;
                }
                continue;
            }
            if token.ty == TokenType::String
                && let Some(newtoken) = self.read_token_internal(loader)
            {
                if newtoken.ty == TokenType::String {
                    token.text.pop();
                    if token.text.len() + newtoken.text.len() >= MAX_TOKEN {
                        self.warn(&format!("string longer than MAX_TOKEN {}", MAX_TOKEN));
                        return None;
                    }
                    token.text.push_str(&newtoken.text[1..]);
                } else {
                    self.unread_source(newtoken);
                }
            }
            if self.skip > 0 {
                continue;
            }
            if token.ty == TokenType::Name
                && let Some(idx) = self.find_define(&token.text)
            {
                let d = self.defines[idx].clone();
                if !self.expand_into_source(&token, &d) {
                    return None;
                }
                continue;
            }
            self.last_token = Some(token.clone());
            return Some(token);
        }
    }

    pub fn read_token(&mut self, loader: &mut dyn FileLoader) -> Option<Token> {
        self.read_token_internal(loader).map(|t| t.guest())
    }

    pub fn unread(&mut self, token: Token) {
        let mut t = Tok {
            text: token.text,
            ty: token.ty,
            subtype: token.subtype,
            int_value: token.int_value as u32 as u64,
            float_value: token.float_value,
            line: token.line,
            lines_crossed: token.lines_crossed,
            whitespace_before: token.whitespace_before,
        };
        if t.ty == TokenType::String {
            t.text = format!("\"{}\"", t.text);
        }
        self.unread_source(t);
    }

    pub fn expect_string(
        &mut self,
        loader: &mut dyn FileLoader,
        expected: &str,
    ) -> Result<Token, Error> {
        match self.read_token_internal(loader) {
            None => {
                self.warn(&format!("couldn't find expected {}", expected));
                Err(self.syntax(&format!("couldn't find expected {}", expected)))
            }
            Some(t) if t.text != expected => {
                self.warn(&format!("expected {}, found {}", expected, t.text));
                Err(self.syntax(&format!("expected {}, found {}", expected, t.text)))
            }
            Some(t) => Ok(t.guest()),
        }
    }

    fn syntax(&self, message: &str) -> Error {
        Error::Syntax {
            filename: self
                .scripts
                .last()
                .map(|s| s.filename.clone())
                .unwrap_or_else(|| self.filename.clone()),
            line: self.scripts.last().map(|s| s.line).unwrap_or(0),
            message: message.to_string(),
        }
    }

    pub fn check_string(&mut self, loader: &mut dyn FileLoader, expected: &str) -> bool {
        match self.read_token_internal(loader) {
            Some(t) if t.text == expected => true,
            Some(t) => {
                self.unread_source(t);
                false
            }
            None => false,
        }
    }

    pub fn skip_until_string(&mut self, loader: &mut dyn FileLoader, target: &str) -> bool {
        while let Some(t) = self.read_token_internal(loader) {
            if t.text == target {
                return true;
            }
        }
        false
    }

    pub fn add_define(&mut self, define: &str) -> Result<(), Error> {
        match define_from_string(define) {
            Some(d) => {
                self.defines.insert(0, d);
                Ok(())
            }
            None => Err(self.syntax(&format!("invalid define {}", define))),
        }
    }

    pub fn file_and_line(&self) -> (&str, i32) {
        // C PC_SourceFileAndLine returns source->filename (the root file)
        // with the current script's line, even inside an include.
        (
            &self.filename,
            self.scripts.last().map(|s| s.line).unwrap_or(0),
        )
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        core::mem::take(&mut self.warnings)
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }
}

fn strip_quotes(s: &str) -> String {
    let mut out = s.to_string();
    if out.starts_with('"') {
        out.remove(0);
    }
    if out.ends_with('"') && !out.is_empty() {
        out.pop();
    }
    out
}

fn convert_path(path: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for c in path.chars() {
        let sep = c == '\\' || c == '/';
        if sep && prev_sep {
            continue;
        }
        out.push(if sep { '/' } else { c });
        prev_sep = sep;
    }
    out
}

fn merge_tokens(t1: &mut Tok, t2: &Tok) -> bool {
    if t1.ty == TokenType::Name && (t2.ty == TokenType::Name || t2.ty == TokenType::Number) {
        t1.text.push_str(&t2.text);
        return true;
    }
    if t1.ty == TokenType::String && t2.ty == TokenType::String {
        t1.text.pop();
        t1.text.push_str(&t2.text[1..]);
        return true;
    }
    false
}

fn operator_priority(op: i32) -> i32 {
    match op {
        26..=28 => 15,
        29 | 30 => 14,
        5 => 7,
        6 => 6,
        7 | 8 | 37 | 38 => 12,
        9 | 10 => 11,
        36 | 35 => 16,
        21 | 22 => 13,
        32 => 10,
        33 => 8,
        34 => 9,
        42 | 43 => 5,
        _ => 0,
    }
}

// ---- handle table ----

const MAX_SOURCEFILES: usize = 64;

pub struct SourceSet {
    globals: GlobalDefines,
    slots: Vec<Option<Source>>,
}

impl SourceSet {
    pub fn new() -> Self {
        SourceSet {
            globals: GlobalDefines::new(),
            slots: (0..MAX_SOURCEFILES).map(|_| None).collect(),
        }
    }

    pub fn add_global_define(&mut self, define: &str) -> Result<(), Error> {
        self.globals.add(define)
    }

    pub fn remove_all_global_defines(&mut self) {
        self.globals.clear();
    }

    pub fn load(&mut self, loader: &mut dyn FileLoader, filename: &str) -> Result<i32, Error> {
        let idx = (1..MAX_SOURCEFILES)
            .find(|&i| self.slots[i].is_none())
            .ok_or_else(|| Error::NotFound {
                filename: filename.to_string(),
            })?;
        let source = Source::load(loader, filename, &self.globals)?;
        self.slots[idx] = Some(source);
        Ok(idx as i32)
    }

    pub fn free(&mut self, handle: i32) -> Result<(), Error> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES || self.slots[handle as usize].is_none()
        {
            return Err(Error::BadHandle { handle });
        }
        self.slots[handle as usize] = None;
        Ok(())
    }

    pub fn read_token(
        &mut self,
        loader: &mut dyn FileLoader,
        handle: i32,
    ) -> Result<Option<Token>, Error> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES {
            return Err(Error::BadHandle { handle });
        }
        match &mut self.slots[handle as usize] {
            Some(s) => Ok(s.read_token(loader)),
            None => Err(Error::BadHandle { handle }),
        }
    }

    pub fn file_and_line(&self, handle: i32) -> Result<(String, i32), Error> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES {
            return Err(Error::BadHandle { handle });
        }
        match &self.slots[handle as usize] {
            Some(s) => {
                let (f, l) = s.file_and_line();
                Ok((f.to_string(), l))
            }
            None => Err(Error::BadHandle { handle }),
        }
    }

    pub fn open_handles(&self) -> Vec<i32> {
        (1..MAX_SOURCEFILES)
            .filter(|&i| self.slots[i].is_some())
            .map(|i| i as i32)
            .collect()
    }

    /// Warnings from a handle's source, for the binder to print in order.
    pub fn take_warnings(&mut self, handle: i32) -> Vec<String> {
        if handle < 1 || handle as usize >= MAX_SOURCEFILES {
            return Vec::new();
        }
        match &mut self.slots[handle as usize] {
            Some(s) => s.take_warnings(),
            None => Vec::new(),
        }
    }
}

impl Default for SourceSet {
    fn default() -> Self {
        Self::new()
    }
}
