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
//! Scaffold status: interfaces are the contract for the executor slices.
//! Bodies marked `executor:` are unimplemented and panic; the differential
//! tests in `tests/` pin the acceptance shape and are ignored until the
//! first body lands.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

/// Longest token text, matching `MAX_TOKENLENGTH` in the guest ABI.
/// Longer tokens are truncated exactly as C truncates them; the
/// differential tests pin where.
pub const MAX_TOKEN: usize = 1024;

/// Token classification, mirroring `TT_*` in `l_script.h`. The numeric
/// values are guest-visible through `pc_token_t.type`, so they are part of
/// the trap contract and must not be renumbered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum TokenType {
    String = 1,
    Literal = 2,
    Number = 3,
    Name = 4,
    Punctuation = 5,
}

/// One token as the guest sees it (`pc_token_t`), plus the source position
/// the C `token_t` carries internally. `int_value` and `float_value` are
/// meaningful only for [`TokenType::Number`], as in C.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub ty: TokenType,
    /// `TT_*` subtype bits (decimal/hex/octal/binary/float/integer/long/
    /// unsigned, punctuation id). Guest-visible; keep C's bit values.
    pub subtype: i32,
    pub int_value: i32,
    pub float_value: f32,
    /// Line the token began on, in the file it came from (includes count
    /// their own lines; see [`Source::file_and_line`]).
    pub line: i32,
    /// Lines crossed in whitespace before this token.
    pub lines_crossed: i32,
    /// True when whitespace preceded the token (`PC_WhiteSpaceBeforeToken`).
    pub whitespace_before: bool,
}

/// Why a load or read failed. C collapses these into a zero handle, a zero
/// return, and a console warning; the binder maps each variant back to
/// exactly that, and the warning text is carried here so it can match.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The loader could not produce the file (missing, unreadable).
    NotFound { filename: String },
    /// A directive or macro was malformed; `message` is the C warning text.
    Syntax {
        filename: String,
        line: i32,
        message: String,
    },
    /// Handle does not name an open source (stale, freed, never opened).
    BadHandle { handle: i32 },
}

/// Where script bytes come from. The product wires this to the VFS; checks
/// wire it to the harness pack. Include files resolve through the same
/// loader, relative to the including file, as C resolves them.
pub trait FileLoader {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>>;
}

/// Global defines: added once, applied to every source opened afterwards
/// (`PC_AddGlobalDefine` / `PC_RemoveAllGlobalDefines`). Botlib's setup
/// adds its defines before loading bot files; guests may add their own.
/// Order matters and duplicates follow C: the differential tests pin both.
#[derive(Clone, Debug, Default)]
pub struct GlobalDefines {
    entries: Vec<String>,
}

impl GlobalDefines {
    pub fn new() -> Self {
        Self::default()
    }

    /// `PC_AddGlobalDefine`: parse `NAME` or `NAME=value` (macro bodies and
    /// parameters follow C's define grammar).
    pub fn add(&mut self, define: &str) -> Result<(), Error> {
        let _ = define;
        todo!("executor: parse and store a global define")
    }

    /// `PC_RemoveGlobalDefine` by name. Removing an absent name is a no-op,
    /// as in C.
    pub fn remove(&mut self, name: &str) {
        let _ = name;
        todo!("executor: remove a global define")
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// One open source: a file, its include stack, macro table, and conditional
/// (`#if`/`#ifdef`/...) state. This is the unit botlib's internal callers
/// use directly (`LoadSourceFile` + `PC_ReadToken`); the handle table below
/// is only the guest-facing wrapper.
pub struct Source {
    filename: String,
    // executor: script stack, defines, indent stack, pushback tokens.
}

impl Source {
    /// `LoadSourceFile`: load through `loader`, seed builtin defines
    /// (`__LINE__`, `__FILE__`, `__DATE__`, `__TIME__`, `__STDC__`) and the
    /// global defines. Date/time builtins take their values from inputs the
    /// caller supplies, never a clock read here; C's values are pinned by
    /// the differential tests.
    pub fn load(
        loader: &mut dyn FileLoader,
        filename: &str,
        globals: &GlobalDefines,
    ) -> Result<Source, Error> {
        let _ = (loader, globals);
        todo!("executor: open a source file")
    }

    /// `LoadSourceMemory`: same, from bytes already in hand. Botlib uses
    /// this for generated text; checks use it for fixtures.
    pub fn from_memory(name: &str, bytes: &[u8], globals: &GlobalDefines) -> Result<Source, Error> {
        let _ = (bytes, globals);
        todo!("executor: open a source from memory")
    }

    /// `PC_ReadToken`: next token after preprocessing (macro expansion,
    /// conditional skipping, includes), or `None` at end of source. C
    /// returns 0 at EOF and on error alike; errors that C warns about are
    /// surfaced through [`Source::take_warnings`] so the binder can print
    /// them in C's order.
    pub fn read_token(&mut self, loader: &mut dyn FileLoader) -> Option<Token> {
        let _ = loader;
        todo!("executor: read and preprocess one token")
    }

    /// `PC_UnreadLastToken` / `PC_UnreadToken`: push a token back so the
    /// next read returns it. Botlib's weight and goal parsers rely on this.
    pub fn unread(&mut self, token: Token) {
        let _ = token;
        todo!("executor: push back a token")
    }

    /// `PC_ExpectTokenString` and friends: read, and fail with C's warning
    /// text when the token is not the expected string.
    pub fn expect_string(
        &mut self,
        loader: &mut dyn FileLoader,
        expected: &str,
    ) -> Result<Token, Error> {
        let _ = (loader, expected);
        todo!("executor: expect a token string")
    }

    /// `PC_CheckTokenString`: consume the next token only if it matches.
    pub fn check_string(&mut self, loader: &mut dyn FileLoader, expected: &str) -> bool {
        let _ = (loader, expected);
        todo!("executor: check a token string")
    }

    /// `PC_SkipUntilString`: discard tokens through the matching string.
    pub fn skip_until_string(&mut self, loader: &mut dyn FileLoader, target: &str) -> bool {
        let _ = (loader, target);
        todo!("executor: skip until a token string")
    }

    /// `PC_AddDefine`: a define scoped to this source only.
    pub fn add_define(&mut self, define: &str) -> Result<(), Error> {
        let _ = define;
        todo!("executor: add a source-local define")
    }

    /// `PC_SourceFileAndLine`: the file and line the parser is currently
    /// in, which inside an include is the included file.
    pub fn file_and_line(&self) -> (&str, i32) {
        todo!("executor: current file and line")
    }

    /// Warnings emitted since the last call, in order, C text verbatim.
    pub fn take_warnings(&mut self) -> Vec<String> {
        todo!("executor: drain warnings")
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }
}

/// The guest-facing handle table: `PC_LoadSourceHandle`,
/// `PC_FreeSourceHandle`, `PC_ReadTokenHandle`, `PC_SourceFileAndLine`.
/// Handles are small integers because the trap ABI says so; allocation and
/// reuse order follow C (`PC_CheckOpenSourceHandles` exists because guests
/// leak them), pinned by differential tests. One table per guest module
/// (cgame, UI) so a leaked handle in one cannot alias the other's source;
/// C shares one table, and whether that sharing is observable is a
/// differential-test question, not an assumption.
pub struct SourceSet {
    globals: GlobalDefines,
    // executor: handle slots.
}

impl SourceSet {
    pub fn new() -> Self {
        SourceSet {
            globals: GlobalDefines::new(),
        }
    }

    pub fn add_global_define(&mut self, define: &str) -> Result<(), Error> {
        self.globals.add(define)
    }

    pub fn remove_all_global_defines(&mut self) {
        self.globals.clear();
    }

    /// Returns the handle, or `Err` where C returns 0.
    pub fn load(&mut self, loader: &mut dyn FileLoader, filename: &str) -> Result<i32, Error> {
        let _ = (loader, filename);
        todo!("executor: allocate a handle and open the source")
    }

    pub fn free(&mut self, handle: i32) -> Result<(), Error> {
        let _ = handle;
        todo!("executor: free a handle")
    }

    pub fn read_token(
        &mut self,
        loader: &mut dyn FileLoader,
        handle: i32,
    ) -> Result<Option<Token>, Error> {
        let _ = (loader, handle);
        todo!("executor: read a token by handle")
    }

    pub fn file_and_line(&self, handle: i32) -> Result<(String, i32), Error> {
        let _ = handle;
        todo!("executor: file and line by handle")
    }

    /// Handles still open, for the `PC_CheckOpenSourceHandles` warning.
    pub fn open_handles(&self) -> Vec<i32> {
        todo!("executor: list open handles")
    }
}

impl Default for SourceSet {
    fn default() -> Self {
        Self::new()
    }
}
