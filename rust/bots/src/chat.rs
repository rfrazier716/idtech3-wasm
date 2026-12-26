//! Bot chat (`be_ai_chat.c`): console-message queue, synonym /
//! random-string / match-template / reply-chat / initial-chat
//! file parsing, reply matching, and chat message construction.
//!
//! C keeps all of this in process globals (`synonyms`,
//! `randomstrings`, `matchtemplates`, `replychats`, the console
//! message heap, the `ichatdata` cache, `botchatstates[]`). Here
//! the globals are one owned [`ChatAi`] value and each bot owns a
//! [`ChatState`], so two instances in one process do not share
//! chat data. Two sharings C does have are preserved because they
//! are observable: reply-chat message recent-times live in
//! [`ChatAi`] (shared by every bot), and an initial chat loaded
//! through the cache is one shared [`InitialChat`] whose
//! recent-times every bot using it sees, unless the
//! `bot_reloadcharacters` libvar forces a fresh copy per bot
//! (`be_ai_chat.c:2221-2272`).
//!
//! Time and randomness are inputs, not globals: callers pass
//! `now` (C `AAS_Time()`) and a [`BotRng`] (C `random()` through
//! `BotLib_Rand`) to the operations that need them. Draw counts
//! match C, including draws whose result is discarded (a weighted
//! synonym list with no word present, a reply chat with no
//! non-recent message).
//!
//! List orders match C's linked lists, which is mostly reverse
//! file order: reply chats, their keys, their messages, initial
//! chat types and messages, and random strings within a list are
//! all prepended as parsed. Synonym lists and entries, random
//! lists, match templates, and match-string alternatives are
//! appended. The orders matter: first match wins for initial
//! chat types and random lists, priority ties in reply chat go
//! to the earliest list entry (last in the file), and reply keys
//! evaluate in list order (reverse file order), with match
//! variables carrying over between keys and reply chats.
//!
//! Exact quirks preserved: reply message selection decrements
//! its random counter before the recent-time check
//! (`be_ai_chat.c:2700-2705`), unlike initial chat, so it can
//! pick a recent message and always picks the first message when
//! every message is recent; reply priority comparison truncates
//! the running best to `int` (`be_ai_chat.c:2690-2714`); match
//! variable offsets are C `char` (`be_ai_chat.h:47`), so a
//! variable starting past byte 127 wraps negative and reads as
//! unset; `BotRemoveTildes` skips the character after a removed
//! tilde, so `"~~a"` keeps one tilde; synonym replacement is
//! word-based with C's delimiter set (`' '`, `'.'`, `','`, `'!'`).
//!
//! Where C has undefined behavior, this module caps instead of
//! reproducing it: messages and variable expansions are bounded
//! by [`MAX_MESSAGE_SIZE`] rather than overflowing fixed buffers
//! (`BotReplyChat`/`BotInitialChat` `strcat` of the variables,
//! `StringReplaceWords` growth, `BotLoadChatMessage`'s fixed
//! 7-byte allowance for a random-string name of any length);
//! a match variable index of 8 or negative is an expansion/parse
//! error rather than an out-of-bounds access
//! (`be_ai_chat.c:2310` tests `num > MAX_MATCHVARIABLES`, letting
//! 8 through; `BotLoadMatchPieces` never tests negative); a
//! non-positive `max_messages` libvar means an empty console
//! heap rather than a heap underflow. Debug-only libvar paths
//! (`bot_testichat`, `bot_testrchat`, developer integrity checks
//! and dump functions) are not ported; they only printed.

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

use script::{FileLoader, GlobalDefines, Source, Token, TokenType};

use crate::character::{Character, MAX_CLIENTS};
use crate::config::{ConfigError, LibVars, Reader, TT_INTEGER};
use crate::ea::ClientCommand;
use crate::rng::BotRng;

/// `MAX_MESSAGE_SIZE` (`be_ai_chat.h:32`): chat and console
/// messages live in buffers this size, so 255 usable bytes.
pub const MAX_MESSAGE_SIZE: usize = 256;
/// `MAX_CHATTYPE_NAME` (`be_ai_chat.h:33`).
pub const MAX_CHATTYPE_NAME: usize = 32;
/// `MAX_MATCHVARIABLES` (`be_ai_chat.h:34`).
pub const MAX_MATCHVARIABLES: usize = 8;
/// `CHAT_GENDERLESS` / `CHAT_GENDERFEMALE` / `CHAT_GENDERMALE`
/// (`be_ai_chat.h:36-38`).
pub const CHAT_GENDERLESS: i32 = 0;
pub const CHAT_GENDERFEMALE: i32 = 1;
pub const CHAT_GENDERMALE: i32 = 2;
/// `CHAT_ALL` / `CHAT_TEAM` / `CHAT_TELL` (`be_ai_chat.h:40-42`):
/// the `sendto` argument of [`ChatState::enter_chat`].
pub const CHAT_ALL: i32 = 0;
pub const CHAT_TEAM: i32 = 1;
pub const CHAT_TELL: i32 = 2;
/// `CHATMESSAGE_RECENTTIME` (`be_ai_chat.c:71`): seconds a used
/// chat message stays out of the random pool.
pub const CHATMESSAGE_RECENTTIME: f32 = 20.0;
/// `ESCAPE_CHAR` (`be_ai_chat.c:50`): wraps the `v<index>` and
/// `r<name>` expansions in a stored chat message.
pub const ESCAPE_CHAR: char = '\u{1}';

/// Reply chat key flags (`be_ai_chat.c:61-69`).
pub const RCKFL_AND: i32 = 1;
pub const RCKFL_NOT: i32 = 2;
pub const RCKFL_NAME: i32 = 4;
pub const RCKFL_STRING: i32 = 8;
pub const RCKFL_VARIABLES: i32 = 16;
pub const RCKFL_BOTNAMES: i32 = 32;
pub const RCKFL_GENDERFEMALE: i32 = 64;
pub const RCKFL_GENDERMALE: i32 = 128;
pub const RCKFL_GENDERLESS: i32 = 256;

/// Characteristic indices the guest reads for chat setup
/// (`game/chars.h:26,71,73`): gender string, chat file, chat
/// name. Named coupling, as in the architecture doc's inventory.
pub const CHARACTERISTIC_GENDER: i32 = 1;
pub const CHARACTERISTIC_CHAT_FILE: i32 = 21;
pub const CHARACTERISTIC_CHAT_NAME: i32 = 22;

/// One queued console message, C `bot_consolemessage_t`
/// (`be_ai_chat.h:45-53`) without the list pointers.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleMessage {
    pub handle: i32,
    pub time: f32,
    pub ty: i32,
    pub message: String,
}

/// One match variable span, C `bot_matchvariable_t`
/// (`be_ai_chat.h:55-59`). `offset` is a C `char`: values wrap
/// past byte 127, and a negative offset means unset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatchVariable {
    pub offset: i8,
    pub length: i32,
}

/// A match result, C `bot_match_t` (`be_ai_chat.h:61-67`).
#[derive(Clone, Debug, PartialEq)]
pub struct BotMatch {
    pub string: String,
    pub ty: i32,
    pub subtype: i32,
    pub variables: [MatchVariable; MAX_MATCHVARIABLES],
}

impl BotMatch {
    /// Zeroed match over `string`, as `BotReplyChat`'s
    /// `Com_Memset` leaves it: variable offsets 0, lengths 0.
    /// ([`ChatAi::find_match`] resets offsets to -1 instead, as
    /// `BotFindMatch` does.)
    pub fn new(string: &str) -> BotMatch {
        BotMatch {
            string: string.to_string(),
            ty: 0,
            subtype: 0,
            variables: [MatchVariable {
                offset: 0,
                length: 0,
            }; MAX_MATCHVARIABLES],
        }
    }

    /// `BotMatchVariable` (`be_ai_chat.c:1488-1508`): the
    /// variable's text, capped at `size - 1` bytes as
    /// `Q_strncpyz` caps it. Out-of-range variable or unset
    /// offset yields `""`. C treats `size < 1` as fatal; here it
    /// yields `""`.
    pub fn variable(&self, variable: i32, size: i32) -> String {
        if variable < 0 || variable >= MAX_MATCHVARIABLES as i32 || size < 1 {
            return String::new();
        }
        let var = self.variables[variable as usize];
        if var.offset < 0 {
            return String::new();
        }
        let start = var.offset as usize;
        let end = (start + var.length.max(0) as usize).min(self.string.len());
        let text = self.string.get(start..end).unwrap_or("");
        truncate_bytes(text, (size - 1) as usize)
    }
}

/// One piece of a match template, C `bot_matchpiece_t`
/// (`be_ai_chat.c:133-139`): a numbered variable, or a set of
/// alternative fixed strings (`"a"|"b"` in the file).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchPiece {
    Variable(i32),
    Strings(Vec<String>),
}

/// One match template, C `bot_matchtemplate_t`
/// (`be_ai_chat.c:141-148`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchTemplate {
    pub context: u32,
    pub ty: i32,
    pub subtype: i32,
    pub pieces: Vec<MatchPiece>,
}

/// One synonym with its selection weight (`be_ai_chat.c:110-115`).
#[derive(Clone, Debug, PartialEq)]
pub struct Synonym {
    pub string: String,
    pub weight: f32,
}

/// A synonym set for one context mask (`be_ai_chat.c:117-123`).
/// The first entry is the canonical form the others collapse to
/// in [`ChatAi::replace_synonyms`].
#[derive(Clone, Debug, PartialEq)]
pub struct SynonymList {
    pub context: u32,
    pub total_weight: f32,
    pub synonyms: Vec<Synonym>,
}

/// A named random-string list (`be_ai_chat.c:101-107`). Strings
/// are in C list order: reverse file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RandomList {
    pub name: String,
    pub strings: Vec<String>,
}

/// One stored chat message with its last-used time, C
/// `bot_chatmessage_t` (`be_ai_chat.c:74-79`). `message` is the
/// encoded form: fixed text with `ESCAPE_CHAR`-wrapped variable
/// and random expansions, exactly as `BotLoadChatMessage` built
/// it. `time` starts at `-2 * CHATMESSAGE_RECENTTIME`.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatMessage {
    pub message: String,
    pub time: f32,
}

impl ChatMessage {
    fn new(message: String) -> ChatMessage {
        ChatMessage {
            message,
            time: -2.0 * CHATMESSAGE_RECENTTIME,
        }
    }
}

/// One reply chat key, C `bot_replychatkey_t`
/// (`be_ai_chat.c:151-157`). `string` holds the string key or
/// the backslash-joined bot names; `match_pieces` the variable
/// template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyKey {
    pub flags: i32,
    pub string: Option<String>,
    pub match_pieces: Option<Vec<MatchPiece>>,
}

/// One reply chat entry, C `bot_replychat_t`
/// (`be_ai_chat.c:159-166`). Keys and messages are in C list
/// order: reverse file order.
#[derive(Clone, Debug, PartialEq)]
pub struct ReplyChat {
    pub keys: Vec<ReplyKey>,
    pub priority: f32,
    pub messages: Vec<ChatMessage>,
}

/// One initial chat type with its lines, C `bot_chattype_t`
/// (`be_ai_chat.c:81-87`). Messages are in C list order: reverse
/// file order. `name` is truncated to `MAX_CHATTYPE_NAME - 1`
/// bytes at load, as C's fixed buffer truncates it.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatType {
    pub name: String,
    pub messages: Vec<ChatMessage>,
}

/// One bot's initial chat lines, C `bot_chat_t`
/// (`be_ai_chat.c:89-92`). Types are in C list order: reverse
/// file order, so a duplicated type name resolves to the last
/// definition in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct InitialChat {
    pub types: Vec<ChatType>,
}

// ---- string helpers (be_ai_chat.c:414-576) ----

/// `IsWhiteSpace` (`be_ai_chat.c:414-427`), inverted name and
/// all: returns false for alphanumerics and `()?:'/,.[]-_+=`,
/// true for everything else, including `'!'`, `'"'`, `';'`,
/// `'<'`, `'>'`, `'~'`, and control characters.
pub fn is_white_space(c: u8) -> bool {
    !(c.is_ascii_alphanumeric()
        || matches!(
            c,
            b'(' | b')'
                | b'?'
                | b':'
                | b'\''
                | b'/'
                | b','
                | b'.'
                | b'['
                | b']'
                | b'-'
                | b'_'
                | b'+'
                | b'='
        ))
}

/// `BotRemoveTildes` (`be_ai_chat.c:434-446`): removes tildes,
/// skipping the character after each removal, so a run of tildes
/// loses only every other one (`"~~a"` becomes `"~a"`).
pub fn remove_tildes(message: &mut String) {
    let mut chars: Vec<char> = message.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '~' {
            chars.remove(i);
        }
        i += 1;
    }
    *message = chars.into_iter().collect();
}

/// `UnifyWhiteSpaces` (`be_ai_chat.c:453-470`): collapse every
/// run of [`is_white_space`] characters to one space, trimming
/// both ends. Note `'!'` counts as whitespace here, so
/// `"hi!!  there"` becomes `"hi there"`, while `"a...b"` is
/// untouched.
pub fn unify_white_spaces(string: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for c in string.chars() {
        if c.is_ascii() && is_white_space(c as u8) {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(c);
        }
    }
    out
}

fn fold(c: u8, case_sensitive: bool) -> u8 {
    if case_sensitive {
        c
    } else {
        c.to_ascii_uppercase()
    }
}

/// `StringContains` (`be_ai_chat.c:477-501`): byte index of the
/// first occurrence of `needle` in `haystack`, or -1. An empty
/// needle matches at 0. Case folding is ASCII `toupper`.
pub fn string_contains(haystack: &str, needle: &str, case_sensitive: bool) -> i32 {
    contains_bytes(haystack.as_bytes(), needle.as_bytes(), case_sensitive)
        .map(|index| index as i32)
        .unwrap_or(-1)
}

fn contains_bytes(haystack: &[u8], needle: &[u8], case_sensitive: bool) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&start| {
        needle
            .iter()
            .enumerate()
            .all(|(j, &c)| fold(haystack[start + j], case_sensitive) == fold(c, case_sensitive))
    })
}

/// `StringContainsWord` (`be_ai_chat.c:508-543`): byte index of
/// the first whole-word occurrence of `needle`, where a word
/// boundary is start/end of string or one of `' '`, `'.'`, `','`,
/// `'!'`. The needle may itself contain spaces (a phrase); only
/// its start must be at a word start the scan visits and the
/// character after it must be a boundary.
pub fn string_contains_word(haystack: &str, needle: &str, case_sensitive: bool) -> Option<usize> {
    contains_word_bytes(haystack.as_bytes(), needle.as_bytes(), case_sensitive)
}

fn is_word_boundary(c: u8) -> bool {
    matches!(c, b' ' | b'.' | b',' | b'!')
}

fn contains_word_bytes(haystack: &[u8], needle: &[u8], case_sensitive: bool) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    // C bounds the scan by `strlen(str1) - strlen(str2)` iterations
    // while the pointer advances word by word; both are kept.
    let iterations = haystack.len() - needle.len();
    let mut pos = 0usize;
    for i in 0..=iterations {
        if i > 0 {
            while pos < haystack.len() && !is_word_boundary(haystack[pos]) {
                pos += 1;
            }
            if pos >= haystack.len() {
                break;
            }
            pos += 1;
        }
        if pos + needle.len() <= haystack.len()
            && needle
                .iter()
                .enumerate()
                .all(|(j, &c)| fold(haystack[pos + j], case_sensitive) == fold(c, case_sensitive))
        {
            let after = pos + needle.len();
            if after >= haystack.len() || is_word_boundary(haystack[after]) {
                return Some(pos);
            }
        }
    }
    None
}

/// `StringReplaceWords` (`be_ai_chat.c:550-576`): replace every
/// whole-word occurrence of `synonym` with `replacement`, except
/// occurrences already covered by the replacement text (the
/// abbreviation case: replacing `"u"` with `"you"` must not
/// rewrite the `u` inside an existing `you`... in word terms, a
/// synonym occurrence inside a replacement occurrence is left
/// alone). The scan resumes after the inserted replacement.
/// Empty synonym or replacement is a no-op here; C's loader
/// rejects empty synonyms, and C itself would not terminate
/// cleanly on them.
fn replace_words(string: &mut String, synonym: &str, replacement: &str) {
    if synonym.is_empty() || replacement.is_empty() {
        return;
    }
    let mut bytes: Vec<u8> = string.as_bytes().to_vec();
    let mut search_from = 0usize;
    while search_from <= bytes.len() {
        let Some(found) = contains_word_bytes(&bytes[search_from..], synonym.as_bytes(), false)
        else {
            break;
        };
        let at = search_from + found;
        // Is this occurrence already inside a replacement?
        let mut covered = false;
        let mut replacement_from = 0usize;
        while replacement_from <= bytes.len() {
            let Some(found) =
                contains_word_bytes(&bytes[replacement_from..], replacement.as_bytes(), false)
            else {
                break;
            };
            let replacement_at = replacement_from + found;
            if replacement_at <= at && at < replacement_at + replacement.len() {
                covered = true;
                break;
            }
            replacement_from = replacement_at + 1;
        }
        if !covered {
            bytes.splice(at..at + synonym.len(), replacement.bytes());
        }
        search_from = at + replacement.len();
    }
    *string = String::from_utf8_lossy(&bytes).into_owned();
}

/// Truncate to at most `max_bytes` bytes on a char boundary, the
/// safe form of `Q_strncpyz` into a `max_bytes + 1` buffer.
fn truncate_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}

// ---- parsers (be_ai_chat.c:608-2199) ----

/// Token reader with one token of lookahead, over the M2
/// [`Reader`]. The lookahead exists so keyword/punctuation checks
/// can reject string tokens: C compares against the raw token
/// text, quotes included, so a quoted `"name"` never matches the
/// `name` reply key or a quoted `"{"` a brace, while the script
/// crate's guest token text has quotes stripped. Every `check` /
/// `expect_str` here therefore also requires a non-string token.
struct Parser<'a> {
    reader: Reader<'a>,
    pending: Option<Token>,
}

impl<'a> Parser<'a> {
    fn new(source: &'a mut Source, loader: &'a mut dyn FileLoader) -> Parser<'a> {
        Parser {
            reader: Reader::new(source, loader),
            pending: None,
        }
    }

    fn error(&self, message: String) -> ConfigError {
        self.reader.error(message)
    }

    fn next(&mut self) -> Option<Token> {
        self.pending.take().or_else(|| self.reader.next())
    }

    fn peek(&mut self) -> Option<&Token> {
        if self.pending.is_none() {
            self.pending = self.reader.next();
        }
        self.pending.as_ref()
    }

    /// `PC_CheckTokenString`: consume the next token only if it
    /// is the given keyword/punctuation.
    fn check(&mut self, expected: &str) -> bool {
        match self.peek() {
            Some(token) if token.ty != TokenType::String && token.text == expected => {
                self.pending = None;
                true
            }
            _ => false,
        }
    }

    /// `PC_ExpectTokenString`.
    fn expect_str(&mut self, expected: &str) -> Result<(), ConfigError> {
        match self.next() {
            None => Err(self.error(format!("couldn't find expected {}", expected))),
            Some(token) if token.ty == TokenType::String || token.text != expected => {
                Err(self.error(format!("expected {}, found {}", expected, token.text)))
            }
            Some(_) => Ok(()),
        }
    }

    /// `PC_ExpectAnyToken`.
    fn expect_any(&mut self) -> Result<Token, ConfigError> {
        self.next()
            .ok_or_else(|| self.error("couldn't read expected token".to_string()))
    }

    /// `PC_ExpectTokenType` with the M2 reader's subtype rule.
    fn expect_type(&mut self, ty: TokenType, subtype: i32) -> Result<Token, ConfigError> {
        let token = self.expect_any()?;
        if token.ty != ty {
            let what = match ty {
                TokenType::String => "string",
                TokenType::Literal => "literal",
                TokenType::Number => "number",
                TokenType::Name => "name",
                TokenType::Punctuation => "punctuation",
            };
            return Err(self.error(format!("expected a {}, found {}", what, token.text)));
        }
        if ty == TokenType::Number && (token.subtype & subtype) != subtype {
            return Err(self.error(format!("expected number subtype, found {}", token.text)));
        }
        Ok(token)
    }
}

fn open_source(loader: &mut dyn FileLoader, filename: &str) -> Result<Option<Source>, ConfigError> {
    let globals = GlobalDefines::new();
    match Source::load(loader, filename, &globals) {
        Ok(source) => Ok(Some(source)),
        Err(script::Error::NotFound { .. }) => Ok(None),
        Err(error) => Err(ConfigError {
            filename: filename.to_string(),
            line: 0,
            message: format!("{:?}", error),
        }),
    }
}

/// `BotLoadChatMessage` (`be_ai_chat.c:877-929`): one
/// comma-separated, `;`-terminated message made of fixed strings,
/// integer variables, and random-string names, returned in the
/// escape-encoded stored form. Any integer is accepted as a
/// variable, including out-of-range ones; expansion rejects
/// those. The length checks are C's: a fixed string must keep
/// the total under [`MAX_MESSAGE_SIZE`], a variable or random
/// name is charged a flat 7 bytes whatever its encoded length.
fn load_chat_message(parser: &mut Parser) -> Result<String, ConfigError> {
    let mut message = String::new();
    loop {
        let token = parser.expect_any()?;
        match token.ty {
            TokenType::String => {
                if message.len() + token.text.len() + 1 > MAX_MESSAGE_SIZE {
                    return Err(parser.error("chat message too long".to_string()));
                }
                message.push_str(&token.text);
            }
            TokenType::Number if token.subtype & TT_INTEGER != 0 => {
                if message.len() + 7 > MAX_MESSAGE_SIZE {
                    return Err(parser.error("chat message too long".to_string()));
                }
                message.push(ESCAPE_CHAR);
                message.push('v');
                message.push_str(&token.int_value.to_string());
                message.push(ESCAPE_CHAR);
            }
            TokenType::Name => {
                if message.len() + 7 > MAX_MESSAGE_SIZE {
                    return Err(parser.error("chat message too long".to_string()));
                }
                message.push(ESCAPE_CHAR);
                message.push('r');
                message.push_str(&token.text);
                message.push(ESCAPE_CHAR);
            }
            _ => {
                return Err(parser.error(format!("unknown message component {}", token.text)));
            }
        }
        if parser.check(";") {
            break;
        }
        parser.expect_str(",")?;
    }
    Ok(message)
}

/// `BotLoadSynonyms` (`be_ai_chat.c:608-769`): context blocks
/// `context { [("word", weight), ...] ... }`, contexts OR-ing as
/// blocks nest. Top-level name/string tokens are silently
/// ignored, as in C (only number and punctuation tokens are
/// handled). A synonym list needs at least two entries and no
/// empty strings.
pub fn parse_synonyms(
    source: &mut Source,
    loader: &mut dyn FileLoader,
) -> Result<Vec<SynonymList>, ConfigError> {
    let mut parser = Parser::new(source, loader);
    let mut lists = Vec::new();
    let mut context: u32 = 0;
    let mut context_stack: Vec<u32> = Vec::new();
    while let Some(token) = parser.next() {
        match token.ty {
            TokenType::Number => {
                context |= token.int_value as u32;
                // C pushes, then errors if the level reached 32,
                // so 31 nested contexts is the maximum.
                if context_stack.len() + 1 >= 32 {
                    return Err(parser.error("more than 32 context levels".to_string()));
                }
                context_stack.push(token.int_value as u32);
                parser.expect_str("{")?;
            }
            TokenType::Punctuation if token.text == "}" => {
                let Some(level) = context_stack.pop() else {
                    return Err(parser.error("too many }".to_string()));
                };
                context &= !level;
            }
            TokenType::Punctuation if token.text == "[" => {
                let mut synonyms = Vec::new();
                let mut total_weight = 0.0f32;
                loop {
                    parser.expect_str("(")?;
                    let word = parser.expect_type(TokenType::String, 0)?;
                    if word.text.is_empty() {
                        return Err(parser.error("empty string".to_string()));
                    }
                    parser.expect_str(",")?;
                    let weight = parser.expect_type(TokenType::Number, 0)?;
                    parser.expect_str(")")?;
                    total_weight += weight.float_value;
                    synonyms.push(Synonym {
                        string: word.text,
                        weight: weight.float_value,
                    });
                    if parser.check("]") {
                        break;
                    }
                    parser.expect_str(",")?;
                }
                if synonyms.len() < 2 {
                    return Err(parser.error("synonym must have at least two entries".to_string()));
                }
                lists.push(SynonymList {
                    context,
                    total_weight,
                    synonyms,
                });
            }
            TokenType::Punctuation => {
                return Err(parser.error(format!("unexpected {}", token.text)));
            }
            _ => {}
        }
    }
    if !context_stack.is_empty() {
        return Err(parser.error("missing }".to_string()));
    }
    Ok(lists)
}

/// Load a synonym file (`syn.c` by default). `Ok(None)` is a
/// missing file, C's NULL return.
pub fn load_synonyms_from_file(
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<Option<Vec<SynonymList>>, ConfigError> {
    match open_source(loader, filename)? {
        None => Ok(None),
        Some(mut source) => Ok(Some(parse_synonyms(&mut source, loader)?)),
    }
}

/// `BotLoadRandomStrings` (`be_ai_chat.c:961-1061`):
/// `name = { "msg"; "msg"; }` lists. Strings within a list are
/// stored in reverse file order (C prepends).
pub fn parse_random_strings(
    source: &mut Source,
    loader: &mut dyn FileLoader,
) -> Result<Vec<RandomList>, ConfigError> {
    let mut parser = Parser::new(source, loader);
    let mut lists = Vec::new();
    while let Some(token) = parser.next() {
        if token.ty != TokenType::Name {
            return Err(parser.error(format!("unknown random {}", token.text)));
        }
        let name = token.text;
        parser.expect_str("=")?;
        parser.expect_str("{")?;
        let mut strings = Vec::new();
        while !parser.check("}") {
            let message = load_chat_message(&mut parser)?;
            strings.insert(0, message);
        }
        lists.push(RandomList { name, strings });
    }
    Ok(lists)
}

/// Load a random-string file (`rnd.c` by default).
pub fn load_random_strings_from_file(
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<Option<Vec<RandomList>>, ConfigError> {
    match open_source(loader, filename)? {
        None => Ok(None),
        Some(mut source) => Ok(Some(parse_random_strings(&mut source, loader)?)),
    }
}

/// `BotLoadMatchPieces` (`be_ai_chat.c:1159-1254`): comma-
/// separated variable indices and `"a"|"b"` string alternatives,
/// terminated by `endtoken` (`"="` in match templates, `")"` in
/// reply keys). Adjacent variables are rejected, unless the
/// intervening string piece has an empty alternative. A negative
/// variable index is rejected here; C accepts it and indexes out
/// of bounds when matching. Returns an empty vec only at end of
/// file before the first piece, C's NULL.
fn load_match_pieces(parser: &mut Parser, endtoken: &str) -> Result<Vec<MatchPiece>, ConfigError> {
    let mut pieces = Vec::new();
    let mut last_was_variable = false;
    while let Some(token) = parser.next() {
        match token.ty {
            TokenType::Number if token.subtype & TT_INTEGER != 0 => {
                if token.int_value >= MAX_MATCHVARIABLES as i32 {
                    return Err(parser.error(format!(
                        "can't have more than {} match variables",
                        MAX_MATCHVARIABLES
                    )));
                }
                if token.int_value < 0 {
                    return Err(
                        parser.error(format!("match variable {} out of range", token.int_value))
                    );
                }
                if last_was_variable {
                    return Err(parser.error("not allowed to have adjacent variables".to_string()));
                }
                last_was_variable = true;
                pieces.push(MatchPiece::Variable(token.int_value));
            }
            TokenType::String => {
                let mut alternatives = vec![token.text];
                let mut empty_string = alternatives[0].is_empty();
                while parser.check("|") {
                    let alternative = parser.expect_type(TokenType::String, 0)?;
                    if alternative.text.is_empty() {
                        empty_string = true;
                    }
                    alternatives.push(alternative.text);
                }
                if !empty_string {
                    last_was_variable = false;
                }
                pieces.push(MatchPiece::Strings(alternatives));
            }
            _ => {
                return Err(parser.error(format!("invalid token {}", token.text)));
            }
        }
        if parser.check(endtoken) {
            break;
        }
        parser.expect_str(",")?;
    }
    Ok(pieces)
}

/// `BotLoadMatchTemplates` (`be_ai_chat.c:1278-1370`):
/// `context { pieces = (type, subtype); ... }` blocks. End of
/// file inside a block ends the load silently, as in C.
pub fn parse_match_templates(
    source: &mut Source,
    loader: &mut dyn FileLoader,
) -> Result<Vec<MatchTemplate>, ConfigError> {
    let mut parser = Parser::new(source, loader);
    let mut templates = Vec::new();
    while let Some(token) = parser.next() {
        if token.ty != TokenType::Number || token.subtype & TT_INTEGER == 0 {
            return Err(parser.error(format!("expected integer, found {}", token.text)));
        }
        let context = token.int_value as u32;
        parser.expect_str("{")?;
        loop {
            if parser.peek().is_none() {
                return Ok(templates);
            }
            if parser.check("}") {
                break;
            }
            let pieces = load_match_pieces(&mut parser, "=")?;
            if pieces.is_empty() {
                return Err(parser.error("match template has no pieces".to_string()));
            }
            parser.expect_str("(")?;
            let ty = parser.expect_type(TokenType::Number, TT_INTEGER)?;
            parser.expect_str(",")?;
            let subtype = parser.expect_type(TokenType::Number, TT_INTEGER)?;
            parser.expect_str(")")?;
            parser.expect_str(";")?;
            templates.push(MatchTemplate {
                context,
                ty: ty.int_value,
                subtype: subtype.int_value,
                pieces,
            });
        }
    }
    Ok(templates)
}

/// Load a match-template file (`match.c` by default).
pub fn load_match_templates_from_file(
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<Option<Vec<MatchTemplate>>, ConfigError> {
    match open_source(loader, filename)? {
        None => Ok(None),
        Some(mut source) => Ok(Some(parse_match_templates(&mut source, loader)?)),
    }
}

/// `BotLoadReplyChat` (`be_ai_chat.c:1846-1999`):
/// `[keys] = priority { "msg"; ... }` entries, where a key is an
/// optional `&`/`!` prefix plus `name`, `female`, `male`, `it`,
/// a `(pieces)` match template, a `<"bot", ...>` name list, or a
/// `"string"`. Entries, keys, and messages are stored in reverse
/// file order (C prepends each). The key-set validity warnings
/// (`BotCheckValidReplyChatKeySet`) only printed in C and are not
/// reproduced.
pub fn parse_reply_chats(
    source: &mut Source,
    loader: &mut dyn FileLoader,
) -> Result<Vec<ReplyChat>, ConfigError> {
    let mut parser = Parser::new(source, loader);
    let mut reply_chats = Vec::new();
    while parser.peek().is_some() {
        parser.expect_str("[")?;
        let mut keys = Vec::new();
        loop {
            let mut key = ReplyKey {
                flags: 0,
                string: None,
                match_pieces: None,
            };
            if parser.check("&") {
                key.flags |= RCKFL_AND;
            } else if parser.check("!") {
                key.flags |= RCKFL_NOT;
            }
            if parser.check("name") {
                key.flags |= RCKFL_NAME;
            } else if parser.check("female") {
                key.flags |= RCKFL_GENDERFEMALE;
            } else if parser.check("male") {
                key.flags |= RCKFL_GENDERMALE;
            } else if parser.check("it") {
                key.flags |= RCKFL_GENDERLESS;
            } else if parser.check("(") {
                key.flags |= RCKFL_VARIABLES;
                let pieces = load_match_pieces(&mut parser, ")")?;
                if pieces.is_empty() {
                    return Err(parser.error("reply key has no match pieces".to_string()));
                }
                key.match_pieces = Some(pieces);
            } else if parser.check("<") {
                key.flags |= RCKFL_BOTNAMES;
                let mut names = String::new();
                loop {
                    let name = parser.expect_type(TokenType::String, 0)?;
                    if !names.is_empty() {
                        names.push('\\');
                    }
                    names.push_str(&name.text);
                    if !parser.check(",") {
                        break;
                    }
                }
                parser.expect_str(">")?;
                key.string = Some(names);
            } else {
                key.flags |= RCKFL_STRING;
                let string = parser.expect_type(TokenType::String, 0)?;
                key.string = Some(string.text);
            }
            keys.insert(0, key);
            parser.check(",");
            if parser.check("]") {
                break;
            }
        }
        parser.expect_str("=")?;
        let priority = parser.expect_type(TokenType::Number, 0)?;
        parser.expect_str("{")?;
        let mut messages = Vec::new();
        while !parser.check("}") {
            let message = load_chat_message(&mut parser)?;
            messages.insert(0, ChatMessage::new(message));
        }
        reply_chats.insert(
            0,
            ReplyChat {
                keys,
                priority: priority.float_value,
                messages,
            },
        );
    }
    Ok(reply_chats)
}

/// Load a reply-chat file (`rchat.c` by default).
pub fn load_reply_chats_from_file(
    loader: &mut dyn FileLoader,
    filename: &str,
) -> Result<Option<Vec<ReplyChat>>, ConfigError> {
    match open_source(loader, filename)? {
        None => Ok(None),
        Some(mut source) => Ok(Some(parse_reply_chats(&mut source, loader)?)),
    }
}

/// `BotLoadInitialChat` (`be_ai_chat.c:2031-2199`): find the
/// `chat "chatname" { type "t" { "msg"; ... } ... }` block
/// (name compared case-insensitively) and parse its types;
/// other chats are skipped by brace counting. A second block
/// with the same name merges its types in, as in C. Types and
/// messages are stored in reverse file order. `Ok(None)` means
/// no chat of that name in the file.
pub fn parse_initial_chat(
    source: &mut Source,
    loader: &mut dyn FileLoader,
    chatname: &str,
) -> Result<Option<InitialChat>, ConfigError> {
    let mut parser = Parser::new(source, loader);
    let mut types = Vec::new();
    let mut found = false;
    while let Some(token) = parser.next() {
        if token.ty == TokenType::String || token.text != "chat" {
            return Err(parser.error(format!("unknown definition {}", token.text)));
        }
        let name = parser.expect_type(TokenType::String, 0)?;
        parser.expect_str("{")?;
        if name.text.eq_ignore_ascii_case(chatname) {
            found = true;
            loop {
                let token = parser.expect_any()?;
                if token.ty != TokenType::String && token.text == "}" {
                    break;
                }
                if token.ty == TokenType::String || token.text != "type" {
                    return Err(parser.error(format!("expected type found {}", token.text)));
                }
                let type_name = parser.expect_type(TokenType::String, 0)?;
                parser.expect_str("{")?;
                let mut messages = Vec::new();
                while !parser.check("}") {
                    let message = load_chat_message(&mut parser)?;
                    messages.insert(0, ChatMessage::new(message));
                }
                types.insert(
                    0,
                    ChatType {
                        name: truncate_bytes(&type_name.text, MAX_CHATTYPE_NAME - 1),
                        messages,
                    },
                );
            }
        } else {
            // Skip the whole chat block, counting nested braces.
            let mut indent = 1;
            while indent > 0 {
                let token = parser.expect_any()?;
                if token.ty != TokenType::String && token.text == "{" {
                    indent += 1;
                } else if token.ty != TokenType::String && token.text == "}" {
                    indent -= 1;
                }
            }
        }
    }
    Ok(if found {
        Some(InitialChat { types })
    } else {
        None
    })
}

/// Load one named chat from a chat file. `Ok(None)` is a missing
/// file or a missing chat name, C's NULL either way.
pub fn load_initial_chat_from_file(
    loader: &mut dyn FileLoader,
    chatfile: &str,
    chatname: &str,
) -> Result<Option<InitialChat>, ConfigError> {
    match open_source(loader, chatfile)? {
        None => Ok(None),
        Some(mut source) => parse_initial_chat(&mut source, loader, chatname),
    }
}

// ---- chat state (be_ai_chat.c:176-190) ----

/// Per-bot chat state, C `bot_chatstate_t`. The guest's integer
/// handle table (`BotAllocChatState`/`BotFreeChatState`) has no
/// equivalent: the caller owns one of these per bot, as with
/// [`crate::ea::ElementaryActions`]. Console messages are queued
/// through [`ChatAi`] because the heap they draw from is shared.
#[derive(Clone, Debug)]
pub struct ChatState {
    gender: i32,
    client: i32,
    name: String,
    chat_message: String,
    handle_counter: i32,
    console: VecDeque<ConsoleMessage>,
    chat: Option<Rc<RefCell<InitialChat>>>,
}

impl Default for ChatState {
    fn default() -> ChatState {
        ChatState::new()
    }
}

impl ChatState {
    pub fn new() -> ChatState {
        ChatState {
            gender: CHAT_GENDERLESS,
            client: 0,
            name: String::new(),
            chat_message: String::new(),
            handle_counter: 0,
            console: VecDeque::new(),
            chat: None,
        }
    }

    pub fn gender(&self) -> i32 {
        self.gender
    }

    pub fn client(&self) -> i32 {
        self.client
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// The currently constructed chat message, before tildes are
    /// removed by [`ChatState::enter_chat`] /
    /// [`ChatState::get_chat_message`].
    pub fn chat_message(&self) -> &str {
        &self.chat_message
    }

    /// Whether an initial chat file is loaded
    /// ([`ChatAi::load_chat_file`]).
    pub fn has_chat_file(&self) -> bool {
        self.chat.is_some()
    }

    /// `BotSetChatGender` (`be_ai_chat.c:2858-2870`): anything
    /// other than female/male becomes genderless.
    pub fn set_gender(&mut self, gender: i32) {
        self.gender = match gender {
            CHAT_GENDERFEMALE => CHAT_GENDERFEMALE,
            CHAT_GENDERMALE => CHAT_GENDERMALE,
            _ => CHAT_GENDERLESS,
        };
    }

    /// `BotSetChatName` (`be_ai_chat.c:2877-2885`): name
    /// truncated to the 32-byte C buffer (31 usable bytes).
    pub fn set_name(&mut self, name: &str, client: i32) {
        self.client = client;
        self.name = truncate_bytes(name, 31);
    }

    /// `BotNextConsoleMessage` (`be_ai_chat.c:367-393`): the
    /// oldest queued message, without removing it. The guest
    /// reads it, decides, then removes it by handle.
    pub fn next_console_message(&self) -> Option<&ConsoleMessage> {
        self.console.front()
    }

    /// `BotNumConsoleMessages` (`be_ai_chat.c:400-407`).
    pub fn num_console_messages(&self) -> usize {
        self.console.len()
    }

    /// `BotNumInitialChats` (`be_ai_chat.c:2486-2506`): lines of
    /// the given type (case-insensitive) in the loaded chat
    /// file. C dereferences the chat pointer unchecked; with no
    /// file loaded this returns 0.
    pub fn num_initial_chats(&self, ty: &str) -> usize {
        let Some(chat) = &self.chat else {
            return 0;
        };
        let chat = chat.borrow();
        chat.types
            .iter()
            .find(|chat_type| chat_type.name.eq_ignore_ascii_case(ty))
            .map(|chat_type| chat_type.messages.len())
            .unwrap_or(0)
    }

    /// `BotChatLength` (`be_ai_chat.c:2790-2797`): byte length
    /// of the constructed message, tildes included.
    pub fn chat_length(&self) -> usize {
        self.chat_message.len()
    }

    /// `BotEnterChat` (`be_ai_chat.c:2804-2833`): remove tildes
    /// and return the client command to send (`say ...`,
    /// `say_team ...`, or `tell <clientto> ...` — no comma,
    /// unlike `EA_Tell`), clearing the message. `None` when
    /// there is no message. Any `sendto` other than team/tell
    /// is [`CHAT_ALL`], as in C's default case.
    pub fn enter_chat(&mut self, clientto: i32, sendto: i32) -> Option<ClientCommand> {
        if self.chat_message.is_empty() {
            return None;
        }
        remove_tildes(&mut self.chat_message);
        let command = match sendto {
            CHAT_TEAM => format!("say_team {}", self.chat_message),
            CHAT_TELL => format!("tell {} {}", clientto, self.chat_message),
            _ => format!("say {}", self.chat_message),
        };
        self.chat_message.clear();
        Some(ClientCommand(command))
    }

    /// `BotGetChatMessage` (`be_ai_chat.c:2840-2851`): remove
    /// tildes, return the message capped at `size - 1` bytes,
    /// and clear it.
    pub fn get_chat_message(&mut self, size: i32) -> String {
        remove_tildes(&mut self.chat_message);
        let message = if size < 1 {
            String::new()
        } else {
            truncate_bytes(&self.chat_message, (size - 1) as usize)
        };
        self.chat_message.clear();
        message
    }
}

// ---- the shared chat data (be_ai_chat.c globals) ----

struct CachedInitialChat {
    filename: String,
    chatname: String,
    chat: Rc<RefCell<InitialChat>>,
}

/// The instance-wide chat data: synonyms, random strings, match
/// templates, reply chats, the initial-chat cache, and the
/// shared console-message heap accounting. C's
/// `BotSetupChatAI`/`BotShutdownChatAI` become
/// [`ChatAi::setup`] and dropping the value; shutdown's freeing
/// of chat states is the caller's, since states are owned
/// values here. (C's shutdown also never frees chat state
/// handle 64 — its loop stops at `MAX_CLIENTS - 1` — which has
/// no equivalent here.)
pub struct ChatAi {
    synonyms: Vec<SynonymList>,
    random_strings: Vec<RandomList>,
    match_templates: Vec<MatchTemplate>,
    reply_chats: Vec<ReplyChat>,
    initial_cache: Vec<CachedInitialChat>,
    max_console_messages: usize,
    console_messages_in_use: usize,
}

impl Default for ChatAi {
    fn default() -> ChatAi {
        ChatAi::new()
    }
}

impl ChatAi {
    /// Empty chat data with the default console heap size
    /// (`max_messages` 1024). Parsers can fill the lists through
    /// [`ChatAi::setup`]; the fields are also readable through
    /// the accessors below for tests and tooling.
    pub fn new() -> ChatAi {
        ChatAi {
            synonyms: Vec::new(),
            random_strings: Vec::new(),
            match_templates: Vec::new(),
            reply_chats: Vec::new(),
            initial_cache: Vec::new(),
            max_console_messages: 1024,
            console_messages_in_use: 0,
        }
    }

    pub fn synonyms(&self) -> &[SynonymList] {
        &self.synonyms
    }

    pub fn random_strings(&self) -> &[RandomList] {
        &self.random_strings
    }

    pub fn match_templates(&self) -> &[MatchTemplate] {
        &self.match_templates
    }

    pub fn reply_chats(&self) -> &[ReplyChat] {
        &self.reply_chats
    }

    pub fn max_console_messages(&self) -> usize {
        self.max_console_messages
    }

    pub fn console_messages_in_use(&self) -> usize {
        self.console_messages_in_use
    }

    /// `BotSetupChatAI` (`be_ai_chat.c:2965-2992`): load the
    /// synonym, random, match, and (unless `nochat`) reply files
    /// named by libvars, materializing the libvar defaults
    /// (`syn.c`, `rnd.c`, `match.c`, `rchat.c`, `nochat` 0,
    /// `max_messages` 1024) in C's order. C always returns
    /// success and leaves a failed file's list empty; here the
    /// failures are collected and returned alongside, missing
    /// file and parse error alike, for the caller to log or
    /// ignore. File names are passed to the loader as-is; C
    /// resolved them under the botfiles base folder
    /// (`PC_SetBaseFolder`), which is the loader's job here.
    pub fn setup(loader: &mut dyn FileLoader, vars: &mut LibVars) -> (ChatAi, Vec<ConfigError>) {
        let mut ai = ChatAi::new();
        let mut errors = Vec::new();
        let synfile = vars.string("synfile", "syn.c").to_string();
        match load_synonyms_from_file(loader, &synfile) {
            Ok(Some(synonyms)) => ai.synonyms = synonyms,
            Ok(None) => errors.push(missing_file(&synfile)),
            Err(error) => errors.push(error),
        }
        let rndfile = vars.string("rndfile", "rnd.c").to_string();
        match load_random_strings_from_file(loader, &rndfile) {
            Ok(Some(random_strings)) => ai.random_strings = random_strings,
            Ok(None) => errors.push(missing_file(&rndfile)),
            Err(error) => errors.push(error),
        }
        let matchfile = vars.string("matchfile", "match.c").to_string();
        match load_match_templates_from_file(loader, &matchfile) {
            Ok(Some(match_templates)) => ai.match_templates = match_templates,
            Ok(None) => errors.push(missing_file(&matchfile)),
            Err(error) => errors.push(error),
        }
        if vars.value("nochat", "0") == 0.0 {
            let rchatfile = vars.string("rchatfile", "rchat.c").to_string();
            match load_reply_chats_from_file(loader, &rchatfile) {
                Ok(Some(reply_chats)) => ai.reply_chats = reply_chats,
                Ok(None) => errors.push(missing_file(&rchatfile)),
                Err(error) => errors.push(error),
            }
        }
        // InitConsoleMessageHeap: (int)LibVarValue("max_messages",
        // "1024"). A non-positive size is an empty heap here;
        // C writes through the allocation.
        let max_messages = vars.value("max_messages", "1024") as i32;
        ai.max_console_messages = if max_messages > 0 {
            max_messages as usize
        } else {
            0
        };
        (ai, errors)
    }

    /// `BotLoadChatFile` (`be_ai_chat.c:2221-2272`): load the
    /// named initial chat into the state, replacing any previous
    /// one (which is dropped first, even if the load then
    /// fails). Unless `bot_reloadcharacters` is set, the chat is
    /// cached by exact file/name and shared with every other bot
    /// loading the same pair, recent-times included; the cache
    /// holds at most `MAX_CLIENTS` entries and a full cache
    /// fails the load before reading the file, as in C. Returns
    /// false on any failure, C's `BLERR_CANNOTLOADICHAT`.
    pub fn load_chat_file(
        &mut self,
        state: &mut ChatState,
        loader: &mut dyn FileLoader,
        vars: &LibVars,
        chatfile: &str,
        chatname: &str,
    ) -> bool {
        state.chat = None;
        if vars.get_value("bot_reloadcharacters") == 0.0 {
            if let Some(cached) = self
                .initial_cache
                .iter()
                .find(|cached| cached.filename == chatfile && cached.chatname == chatname)
            {
                state.chat = Some(Rc::clone(&cached.chat));
                return true;
            }
            if self.initial_cache.len() >= MAX_CLIENTS {
                return false;
            }
            let Ok(Some(chat)) = load_initial_chat_from_file(loader, chatfile, chatname) else {
                return false;
            };
            let chat = Rc::new(RefCell::new(chat));
            self.initial_cache.push(CachedInitialChat {
                filename: chatfile.to_string(),
                chatname: chatname.to_string(),
                chat: Rc::clone(&chat),
            });
            state.chat = Some(chat);
            true
        } else {
            let Ok(Some(chat)) = load_initial_chat_from_file(loader, chatfile, chatname) else {
                return false;
            };
            state.chat = Some(Rc::new(RefCell::new(chat)));
            true
        }
    }

    /// The guest's chat setup (`ai_main.c:1222-1240`): read the
    /// chat file/name and gender characteristics, set the
    /// gender, and load the chat file. Missing string
    /// characteristics read as `""` (C leaves the guest's buffer
    /// untouched, which in practice is empty). Gender is the
    /// first character: `f`/`F` female, `m`/`M` male, anything
    /// else genderless.
    pub fn load_chat_file_for_character(
        &mut self,
        state: &mut ChatState,
        loader: &mut dyn FileLoader,
        vars: &LibVars,
        character: &Character,
    ) -> bool {
        let gender = character.string(CHARACTERISTIC_GENDER).unwrap_or("");
        state.set_gender(match gender.chars().next() {
            Some('f' | 'F') => CHAT_GENDERFEMALE,
            Some('m' | 'M') => CHAT_GENDERMALE,
            _ => CHAT_GENDERLESS,
        });
        let chatfile = character
            .string(CHARACTERISTIC_CHAT_FILE)
            .unwrap_or("")
            .to_string();
        let chatname = character
            .string(CHARACTERISTIC_CHAT_NAME)
            .unwrap_or("")
            .to_string();
        self.load_chat_file(state, loader, vars, &chatfile, &chatname)
    }

    /// `BotQueueConsoleMessage` (`be_ai_chat.c:326-360`): append
    /// a message stamped `now`, truncated to 255 bytes, with the
    /// state's next handle (counting up, wrapping 8192 back to
    /// 1). Returns false when the shared heap is full, C's
    /// "empty console message heap" error; the handle counter
    /// does not advance in that case, as in C.
    pub fn queue_console_message(
        &mut self,
        state: &mut ChatState,
        ty: i32,
        message: &str,
        now: f32,
    ) -> bool {
        if self.console_messages_in_use >= self.max_console_messages {
            return false;
        }
        state.handle_counter += 1;
        if state.handle_counter <= 0 || state.handle_counter > 8192 {
            state.handle_counter = 1;
        }
        state.console.push_back(ConsoleMessage {
            handle: state.handle_counter,
            time: now,
            ty,
            message: truncate_bytes(message, MAX_MESSAGE_SIZE - 1),
        });
        self.console_messages_in_use += 1;
        true
    }

    /// `BotRemoveConsoleMessage` (`be_ai_chat.c:296-319`):
    /// remove the first message with the given handle, returning
    /// it to the heap. False if there is none.
    pub fn remove_console_message(&mut self, state: &mut ChatState, handle: i32) -> bool {
        let Some(index) = state
            .console
            .iter()
            .position(|message| message.handle == handle)
        else {
            return false;
        };
        state.console.remove(index);
        self.console_messages_in_use -= 1;
        true
    }

    /// `BotFreeChatState` (`be_ai_chat.c:2931-2958`) as far as it
    /// applies to an owned state: return its console messages to
    /// the heap and reset it to fresh. The cached initial chat
    /// is not freed (C frees it only under
    /// `bot_reloadcharacters`, corrupting the cache if the
    /// libvar was toggled; the `Rc` here just drops).
    pub fn free_chat_state(&mut self, state: &mut ChatState) {
        self.console_messages_in_use -= state.console.len();
        *state = ChatState::new();
    }

    /// `BotResetChatAI` (`be_ai_chat.c:2892-2904`): clear every
    /// reply message's recent-time (to 0, not the load-time
    /// -40).
    pub fn reset_reply_times(&mut self) {
        for reply_chat in &mut self.reply_chats {
            for message in &mut reply_chat.messages {
                message.time = 0.0;
            }
        }
    }

    /// `BotReplaceSynonyms` (`be_ai_chat.c:777-790`): for each
    /// synonym list whose context overlaps `context`, replace
    /// every non-canonical synonym word with the canonical first
    /// entry.
    pub fn replace_synonyms(&self, string: &mut String, context: u32) {
        for list in &self.synonyms {
            if list.context & context == 0 || list.synonyms.is_empty() {
                continue;
            }
            let canonical = list.synonyms[0].string.clone();
            for synonym in &list.synonyms[1..] {
                replace_words(string, &synonym.string, &canonical);
            }
        }
    }

    /// `BotReplaceWeightedSynonyms` (`be_ai_chat.c:797-823`):
    /// for each overlapping synonym list, draw a weighted-random
    /// replacement and rewrite every other synonym word to it.
    /// The draw happens per overlapping list whether or not any
    /// synonym occurs in the string; a draw of exactly 0 skips
    /// the list, as in C.
    pub fn replace_weighted_synonyms(&self, string: &mut String, context: u32, rng: &mut BotRng) {
        for list in &self.synonyms {
            if list.context & context == 0 {
                continue;
            }
            let weight = rng.random() * list.total_weight;
            if weight == 0.0 {
                continue;
            }
            let mut current = 0.0f32;
            let mut replacement = None;
            for (index, synonym) in list.synonyms.iter().enumerate() {
                current += synonym.weight;
                if weight < current {
                    replacement = Some(index);
                    break;
                }
            }
            let Some(replacement) = replacement else {
                continue;
            };
            let replacement_string = list.synonyms[replacement].string.clone();
            for (index, synonym) in list.synonyms.iter().enumerate() {
                if index == replacement {
                    continue;
                }
                replace_words(string, &synonym.string, &replacement_string);
            }
        }
    }

    /// `BotReplaceReplySynonyms` (`be_ai_chat.c:830-870`): scan
    /// word by word; a word that is a non-canonical synonym (in
    /// an overlapping context) is replaced by the canonical
    /// form, unless the canonical form is already there. At most
    /// one replacement per word.
    pub fn replace_reply_synonyms(&self, string: &mut String, context: u32) {
        let mut bytes: Vec<u8> = string.as_bytes().to_vec();
        let mut pos = 0usize;
        while pos < bytes.len() {
            while pos < bytes.len() && bytes[pos] <= b' ' {
                pos += 1;
            }
            if pos >= bytes.len() {
                break;
            }
            'lists: for list in &self.synonyms {
                if list.context & context == 0 || list.synonyms.is_empty() {
                    continue;
                }
                let canonical = &list.synonyms[0].string;
                for synonym in &list.synonyms[1..] {
                    if contains_word_bytes(&bytes[pos..], synonym.string.as_bytes(), false)
                        != Some(0)
                    {
                        continue;
                    }
                    if contains_word_bytes(&bytes[pos..], canonical.as_bytes(), false) == Some(0) {
                        continue;
                    }
                    bytes.splice(pos..pos + synonym.string.len(), canonical.bytes());
                    break 'lists;
                }
            }
            while pos < bytes.len() && bytes[pos] > b' ' {
                pos += 1;
            }
        }
        *string = String::from_utf8_lossy(&bytes).into_owned();
    }

    /// `RandomString` (`be_ai_chat.c:1068-1090`): a uniform
    /// random entry from the named list (first list of that name
    /// wins), in stored (reverse file) order. The draw is
    /// consumed when the name matches, even for an empty list,
    /// which then returns `None`, as in C.
    pub fn random_string(&self, name: &str, rng: &mut BotRng) -> Option<&str> {
        for list in &self.random_strings {
            if list.name == name {
                let index = (rng.random() * list.strings.len() as f32) as usize;
                return list.strings.get(index).map(|string| string.as_str());
            }
        }
        None
    }

    /// `BotFindMatch` (`be_ai_chat.c:1454-1481`): match `string`
    /// (truncated to 255 bytes, trailing newlines stripped)
    /// against the match templates whose context overlaps
    /// `context`, in file order. Variable offsets start at -1
    /// for each template tried.
    pub fn find_match(&self, string: &str, context: u32) -> Option<BotMatch> {
        let mut string = truncate_bytes(string, MAX_MESSAGE_SIZE - 1);
        while string.ends_with('\n') {
            string.pop();
        }
        for template in &self.match_templates {
            if template.context & context == 0 {
                continue;
            }
            let mut match_ = BotMatch::new(&string);
            for variable in &mut match_.variables {
                variable.offset = -1;
            }
            if strings_match(&template.pieces, &mut match_) {
                match_.ty = template.ty;
                match_.subtype = template.subtype;
                return Some(match_);
            }
        }
        None
    }

    /// `BotExpandChatMessage` (`be_ai_chat.c:2279-2393`): one
    /// expansion pass over a stored message. Variables come from
    /// `match_`, with synonyms in `vcontext` replaced (reply
    /// form when `reply`); random names draw from the random
    /// lists; finally weighted synonyms in `mcontext` are
    /// replaced. Returns the output and whether a random string
    /// was expanded, which is what makes
    /// [`ChatAi::construct_chat_message`] iterate. On error
    /// (unknown random name, variable index out of range, output
    /// reaching [`MAX_MESSAGE_SIZE`]) the partial output is
    /// returned with `false`, as C leaves the partial buffer in
    /// the chat state, minus C's stale tail bytes.
    pub fn expand_chat_message(
        &self,
        message: &str,
        mcontext: u32,
        match_: &BotMatch,
        vcontext: u32,
        reply: bool,
        rng: &mut BotRng,
    ) -> (String, bool) {
        let bytes = message.as_bytes();
        let mut output = String::new();
        let mut expansion = false;
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == ESCAPE_CHAR as u8 {
                pos += 1;
                match bytes.get(pos) {
                    Some(b'v') => {
                        pos += 1;
                        let mut num: i64 = 0;
                        while pos < bytes.len() && bytes[pos] != ESCAPE_CHAR as u8 {
                            num = num
                                .saturating_mul(10)
                                .saturating_add(bytes[pos] as i64 - '0' as i64);
                            pos += 1;
                        }
                        if pos < bytes.len() {
                            pos += 1;
                        }
                        if num < 0 || num >= MAX_MATCHVARIABLES as i64 {
                            return (output, false);
                        }
                        let variable = match_.variables[num as usize];
                        if variable.offset >= 0 {
                            let start = variable.offset as usize;
                            let end =
                                (start + variable.length.max(0) as usize).min(match_.string.len());
                            let mut temp = match_.string.get(start..end).unwrap_or("").to_string();
                            if reply {
                                self.replace_reply_synonyms(&mut temp, vcontext);
                            } else {
                                self.replace_synonyms(&mut temp, vcontext);
                            }
                            if output.len() + temp.len() >= MAX_MESSAGE_SIZE {
                                return (output, false);
                            }
                            output.push_str(&temp);
                        }
                    }
                    Some(b'r') => {
                        pos += 1;
                        let start = pos;
                        while pos < bytes.len() && bytes[pos] != ESCAPE_CHAR as u8 {
                            pos += 1;
                        }
                        let name = &message[start..pos];
                        if pos < bytes.len() {
                            pos += 1;
                        }
                        let Some(random) = self.random_string(name, rng) else {
                            return (output, false);
                        };
                        if output.len() + random.len() >= MAX_MESSAGE_SIZE {
                            return (output, false);
                        }
                        output.push_str(random);
                        expansion = true;
                    }
                    _ => {
                        // Invalid escape: C prints fatal and falls
                        // through, outputting the character after
                        // the escape as plain text next iteration.
                        continue;
                    }
                }
            } else {
                let ch_len = utf8_len(bytes[pos]);
                let end = (pos + ch_len).min(bytes.len());
                output.push_str(&message[pos..end]);
                pos = end;
                if output.len() >= MAX_MESSAGE_SIZE {
                    break;
                }
            }
        }
        self.replace_weighted_synonyms(&mut output, mcontext, rng);
        (output, expansion)
    }

    /// `BotConstructChatMessage` (`be_ai_chat.c:2400-2420`):
    /// expand until no random string was expanded, at most 10
    /// passes, so random strings can nest through other random
    /// strings.
    pub fn construct_chat_message(
        &self,
        message: &str,
        mcontext: u32,
        match_: &BotMatch,
        vcontext: u32,
        reply: bool,
        rng: &mut BotRng,
    ) -> String {
        let mut source = message.to_string();
        let mut output = String::new();
        for _ in 0..10 {
            let (expanded, expansion) =
                self.expand_chat_message(&source, mcontext, match_, vcontext, reply, rng);
            output = expanded;
            if !expansion {
                break;
            }
            source = output.clone();
        }
        output
    }

    /// `BotInitialChat` (`be_ai_chat.c:2513-2586`): choose a
    /// line of the given type from the state's chat file and
    /// construct it into the state's chat message, with `vars`
    /// as variables 0-7. No chat file, unknown type, or an empty
    /// type leaves the previous message untouched, as in C.
    pub fn initial_chat(
        &self,
        state: &mut ChatState,
        ty: &str,
        mcontext: u32,
        vars: &[Option<&str>; MAX_MATCHVARIABLES],
        now: f32,
        rng: &mut BotRng,
    ) {
        let Some(chat) = state.chat.clone() else {
            return;
        };
        let message = {
            let mut chat = chat.borrow_mut();
            choose_initial_chat_message(&mut chat, ty, now, rng)
        };
        let Some(message) = message else {
            return;
        };
        let mut match_ = BotMatch::new("");
        append_vars(&mut match_, vars);
        state.chat_message =
            self.construct_chat_message(&message, mcontext, &match_, 0, false, rng);
    }

    /// `BotReplyChat` (`be_ai_chat.c:2634-2783`): find the
    /// highest-priority reply chat whose keys match `message`
    /// for this bot, choose one of its lines, and construct it
    /// into the state's chat message. Returns whether a reply
    /// was found; the previous message is untouched otherwise.
    /// `vars` overwrite match variables 0-7 where present, after
    /// matching, exactly as C appends them to the best match.
    ///
    /// Key semantics: `&` keys must match, `!` keys must not,
    /// and at least one unprefixed key must match. The match
    /// object is shared across all keys and reply chats, so
    /// variables set by an earlier template key (even in a
    /// losing reply chat) are visible to the winner unless
    /// overwritten. Selection quirks are in the module docs.
    #[allow(clippy::too_many_arguments)]
    pub fn reply_chat(
        &mut self,
        state: &mut ChatState,
        message: &str,
        mcontext: u32,
        vcontext: u32,
        vars: &[Option<&str>; MAX_MATCHVARIABLES],
        now: f32,
        rng: &mut BotRng,
    ) -> bool {
        let mut match_ = BotMatch::new(message);
        let mut best_priority: i32 = -1;
        let mut best: Option<(usize, usize, BotMatch)> = None;
        for (reply_index, reply_chat) in self.reply_chats.iter().enumerate() {
            let mut found = false;
            for key in &reply_chat.keys {
                let result = if key.flags & RCKFL_NAME != 0 {
                    string_contains(message, &state.name, false) != -1
                } else if key.flags & RCKFL_BOTNAMES != 0 {
                    string_contains(key.string.as_deref().unwrap_or(""), &state.name, false) != -1
                } else if key.flags & RCKFL_GENDERFEMALE != 0 {
                    state.gender == CHAT_GENDERFEMALE
                } else if key.flags & RCKFL_GENDERMALE != 0 {
                    state.gender == CHAT_GENDERMALE
                } else if key.flags & RCKFL_GENDERLESS != 0 {
                    state.gender == CHAT_GENDERLESS
                } else if key.flags & RCKFL_VARIABLES != 0 {
                    match &key.match_pieces {
                        Some(pieces) => strings_match(pieces, &mut match_),
                        None => false,
                    }
                } else if key.flags & RCKFL_STRING != 0 {
                    string_contains_word(message, key.string.as_deref().unwrap_or(""), false)
                        .is_some()
                } else {
                    false
                };
                if key.flags & RCKFL_AND != 0 {
                    if !result {
                        found = false;
                        break;
                    }
                } else if key.flags & RCKFL_NOT != 0 {
                    if result {
                        found = false;
                        break;
                    }
                } else if result {
                    found = true;
                }
            }
            if found && reply_chat.priority > best_priority as f32 {
                let num_chat_messages = reply_chat
                    .messages
                    .iter()
                    .filter(|message| message.time <= now)
                    .count();
                let mut num = (rng.random() * num_chat_messages as f32) as i32;
                let mut picked = None;
                for (message_index, message) in reply_chat.messages.iter().enumerate() {
                    // C decrements before the recent check
                    // (be_ai_chat.c:2700-2705), so recent
                    // messages consume the counter and can be
                    // picked; with none eligible, num is 0 and
                    // the first message is picked.
                    num -= 1;
                    if num < 0 {
                        picked = Some(message_index);
                        break;
                    }
                    if message.time > now {
                        continue;
                    }
                }
                if let Some(message_index) = picked {
                    best = Some((reply_index, message_index, match_.clone()));
                    best_priority = reply_chat.priority as i32;
                }
            }
        }
        let Some((reply_index, message_index, mut best_match)) = best else {
            return false;
        };
        append_vars(&mut best_match, vars);
        self.reply_chats[reply_index].messages[message_index].time = now + CHATMESSAGE_RECENTTIME;
        let message = self.reply_chats[reply_index].messages[message_index]
            .message
            .clone();
        state.chat_message =
            self.construct_chat_message(&message, mcontext, &best_match, vcontext, true, rng);
        true
    }
}

fn missing_file(filename: &str) -> ConfigError {
    ConfigError {
        filename: filename.to_string(),
        line: 0,
        message: "couldn't load".to_string(),
    }
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

/// Append the caller's variables to a match, C's repeated
/// `strcat` + offset/length assignment in `BotInitialChat` and
/// `BotReplyChat`. Offsets wrap through `i8` as C's `char`
/// offset does.
fn append_vars(match_: &mut BotMatch, vars: &[Option<&str>; MAX_MATCHVARIABLES]) {
    for (index, var) in vars.iter().enumerate() {
        if let Some(var) = var {
            match_.variables[index].offset = match_.string.len() as i8;
            match_.variables[index].length = var.len() as i32;
            match_.string.push_str(var);
        }
    }
}

/// `BotChooseInitialChatMessage` (`be_ai_chat.c:2428-2479`):
/// uniform random line of the type among those not used in the
/// last [`CHATMESSAGE_RECENTTIME`] seconds, marking the chosen
/// one used; if every line is recent, the least recently used
/// one, unmarked. Type lookup is case-insensitive, first in
/// list order.
fn choose_initial_chat_message(
    chat: &mut InitialChat,
    ty: &str,
    now: f32,
    rng: &mut BotRng,
) -> Option<String> {
    let chat_type = chat
        .types
        .iter_mut()
        .find(|chat_type| chat_type.name.eq_ignore_ascii_case(ty))?;
    let num_chat_messages = chat_type
        .messages
        .iter()
        .filter(|message| message.time <= now)
        .count();
    if num_chat_messages == 0 {
        // C: besttime starts 0 and `!besttime` means unset, so a
        // message stamped exactly 0 does not stick as best.
        let mut best_time = 0.0f32;
        let mut best: Option<&ChatMessage> = None;
        for message in &chat_type.messages {
            if best_time == 0.0 || message.time < best_time {
                best = Some(message);
                best_time = message.time;
            }
        }
        return best.map(|message| message.message.clone());
    }
    let mut num = (rng.random() * num_chat_messages as f32) as i32;
    for message in &mut chat_type.messages {
        if message.time > now {
            continue;
        }
        num -= 1;
        if num < 0 {
            message.time = now + CHATMESSAGE_RECENTTIME;
            return Some(message.message.clone());
        }
    }
    None
}

/// `StringsMatch` (`be_ai_chat.c:1377-1447`): match template
/// pieces against `match_.string` left to right. A string piece
/// must occur at the current position, unless a variable piece
/// precedes it, in which case its first occurrence ends the
/// variable; alternatives are tried in order, an empty
/// alternative matching in place without closing the variable.
/// A trailing variable takes the rest of the string; without
/// one, the pieces must consume the string exactly.
fn strings_match(pieces: &[MatchPiece], match_: &mut BotMatch) -> bool {
    let mut last_variable: i32 = -1;
    let mut pos = 0usize;
    for piece in pieces {
        match piece {
            MatchPiece::Strings(alternatives) => {
                let mut new_pos: Option<usize> = None;
                let mut matched_len = 0usize;
                for alternative in alternatives {
                    if alternative.is_empty() {
                        new_pos = Some(pos);
                        matched_len = 0;
                        break;
                    }
                    let Some(index) = contains_bytes(
                        &match_.string.as_bytes()[pos..],
                        alternative.as_bytes(),
                        false,
                    ) else {
                        continue;
                    };
                    if last_variable >= 0 {
                        let variable = &mut match_.variables[last_variable as usize];
                        variable.length = (pos + index) as i32 - variable.offset as i32;
                        last_variable = -1;
                        new_pos = Some(pos + index);
                        matched_len = alternative.len();
                        break;
                    } else if index == 0 {
                        new_pos = Some(pos);
                        matched_len = alternative.len();
                        break;
                    }
                }
                let Some(new_pos) = new_pos else {
                    return false;
                };
                pos = new_pos + matched_len;
            }
            MatchPiece::Variable(variable) => {
                if *variable < 0 || *variable >= MAX_MATCHVARIABLES as i32 {
                    return false;
                }
                match_.variables[*variable as usize].offset = pos as i8;
                last_variable = *variable;
            }
        }
    }
    if last_variable >= 0 || pos >= match_.string.len() {
        if last_variable >= 0 {
            match_.variables[last_variable as usize].length = (match_.string.len() - pos) as i32;
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::character::Characteristic;

    struct MemLoader(Vec<(String, Vec<u8>)>);

    impl FileLoader for MemLoader {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            self.0
                .iter()
                .find(|(name, _)| name == filename)
                .map(|(_, bytes)| bytes.clone())
        }
    }

    fn loader(files: &[(&str, &str)]) -> MemLoader {
        MemLoader(
            files
                .iter()
                .map(|(name, text)| (name.to_string(), text.as_bytes().to_vec()))
                .collect(),
        )
    }

    const SYN: &str = r#"
        1 {
            [("hello", 1), ("hi", 1), ("hey", 2)]
            [("you", 1), ("u", 1)]
        }
        16 {
            [("yes", 1), ("yeah", 1)]
        }
    "#;
    const RND: &str = r#"
        greeting = { "hello there"; "hi ", 0, "!"; }
        inner = { "deep"; }
        outer = { inner; }
        selfish = { selfish; }
    "#;
    const MATCH: &str = r#"
        2 {
            "kill ", 0, " with ", 1 = (3, 4);
            0, " died" = (5, 6);
        }
        4 {
            "hi" = (1, 1);
        }
    "#;
    const RCHAT: &str = r#"
        ["hello"] = 1 { "plain hello"; }
        [&name, "hello"] = 5 { "named hello"; }
        [! "bye", "hello"] = 3 { "not bye hello"; }
        [&female, "hello"] = 4 { "lady hello"; }
        [("my name is ", 0)] = 2 { "nice to meet you ", 0; }
        [&<"Crash", "Other">, "hello"] = 6 { "botname hello"; }
    "#;
    const ICHAT: &str = r#"
        chat "crash" {
            type "game_enter" { "hello ", 0; "hey"; }
            type "death" { greeting; }
        }
        chat "other" {
            type "game_enter" { "other line"; }
        }
    "#;

    fn setup_ai() -> (ChatAi, MemLoader, LibVars) {
        let mut loader = loader(&[
            ("syn.c", SYN),
            ("rnd.c", RND),
            ("match.c", MATCH),
            ("rchat.c", RCHAT),
            ("crash_c.c", ICHAT),
        ]);
        let mut vars = LibVars::new();
        let (ai, errors) = ChatAi::setup(&mut loader, &mut vars);
        assert!(errors.is_empty(), "setup errors: {:?}", errors);
        (ai, loader, vars)
    }

    const NO_VARS: [Option<&str>; MAX_MATCHVARIABLES] = [None; MAX_MATCHVARIABLES];

    fn vars0(var0: &str) -> [Option<&str>; MAX_MATCHVARIABLES] {
        let mut vars = NO_VARS;
        vars[0] = Some(var0);
        vars
    }

    #[test]
    fn string_helpers_match_c() {
        // StringContains: empty needle matches at 0.
        assert_eq!(string_contains("abc", "", false), 0);
        assert_eq!(string_contains("aBc", "bc", false), 1);
        assert_eq!(string_contains("aBc", "bc", true), -1);
        assert_eq!(string_contains("ab", "abc", false), -1);
        // StringContainsWord: boundaries are space . , !
        assert_eq!(string_contains_word("say hi there", "hi", false), Some(4));
        assert_eq!(string_contains_word("history", "hi", false), None);
        assert_eq!(string_contains_word("hi!", "hi", false), Some(0));
        assert_eq!(string_contains_word("hi-there", "hi", false), None);
        assert_eq!(
            string_contains_word("thank you very", "thank you", false),
            Some(0)
        );
        // IsWhiteSpace is inverted: '!' is whitespace, '.' is not.
        assert!(is_white_space(b'!'));
        assert!(is_white_space(b' '));
        assert!(!is_white_space(b'.'));
        assert!(!is_white_space(b'a'));
        assert_eq!(unify_white_spaces("  hi!!  there  "), "hi there");
        assert_eq!(unify_white_spaces("a...b"), "a...b");
        assert_eq!(unify_white_spaces(""), "");
        // BotRemoveTildes skips the char after a removal.
        let mut message = "~~a".to_string();
        remove_tildes(&mut message);
        assert_eq!(message, "~a");
        let mut message = "a~b~c".to_string();
        remove_tildes(&mut message);
        assert_eq!(message, "abc");
    }

    #[test]
    fn setup_loads_all_files_and_materializes_libvars() {
        let (ai, _loader, vars) = setup_ai();
        assert_eq!(ai.synonyms().len(), 3);
        assert_eq!(ai.random_strings().len(), 4);
        assert_eq!(ai.match_templates().len(), 3);
        assert_eq!(ai.reply_chats().len(), 6);
        assert_eq!(ai.max_console_messages(), 1024);
        assert_eq!(vars.get_string("synfile"), "syn.c");
        assert_eq!(vars.get_string("rchatfile"), "rchat.c");
        assert_eq!(vars.get_value("nochat"), 0.0);
        // Reply chats are stored in reverse file order.
        assert_eq!(ai.reply_chats()[0].priority, 6.0);
        assert_eq!(ai.reply_chats()[5].priority, 1.0);
        // Random strings within a list are reverse file order.
        let greeting = &ai.random_strings()[0];
        assert_eq!(greeting.name, "greeting");
        assert_eq!(greeting.strings[1], "hello there");
    }

    #[test]
    fn setup_nochat_and_missing_files() {
        let mut loader = loader(&[("syn.c", SYN)]);
        let mut vars = LibVars::new();
        vars.set("nochat", "1");
        vars.set("max_messages", "2");
        let (ai, errors) = ChatAi::setup(&mut loader, &mut vars);
        // rnd.c and match.c missing; rchat.c not attempted.
        assert_eq!(errors.len(), 2);
        assert_eq!(ai.synonyms().len(), 3);
        assert!(ai.reply_chats().is_empty());
        assert_eq!(ai.max_console_messages(), 2);
    }

    #[test]
    fn console_queue_heap_handles_and_wrap() {
        let (mut ai, _loader, _vars) = setup_ai();
        ai.max_console_messages = 2;
        let mut state = ChatState::new();
        assert!(ai.queue_console_message(&mut state, 1, "first", 10.0));
        assert!(ai.queue_console_message(&mut state, 2, "second", 11.0));
        // Shared heap full.
        assert!(!ai.queue_console_message(&mut state, 1, "third", 12.0));
        assert_eq!(state.num_console_messages(), 2);
        let next = state.next_console_message().unwrap();
        assert_eq!((next.handle, next.ty, next.time), (1, 1, 10.0));
        assert_eq!(next.message, "first");
        assert!(ai.remove_console_message(&mut state, 1));
        assert!(!ai.remove_console_message(&mut state, 1));
        // The failed queue did not consume a handle.
        assert!(ai.queue_console_message(&mut state, 1, "third", 12.0));
        assert_eq!(state.console.back().unwrap().handle, 3);
        // Freeing returns both slots to the heap.
        ai.free_chat_state(&mut state);
        assert_eq!(ai.console_messages_in_use(), 0);
        assert_eq!(state.num_console_messages(), 0);
        // Handle counter wraps 8192 -> 1.
        state.handle_counter = 8192;
        assert!(ai.queue_console_message(&mut state, 0, "wrap", 0.0));
        assert_eq!(state.next_console_message().unwrap().handle, 1);
        // Long messages truncate to 255 bytes.
        let long = "x".repeat(300);
        ai.max_console_messages = 10;
        assert!(ai.queue_console_message(&mut state, 0, &long, 0.0));
        assert_eq!(state.console.back().unwrap().message.len(), 255);
    }

    #[test]
    fn synonyms_replace_collapse_to_canonical() {
        let (ai, _loader, _vars) = setup_ai();
        let mut string = "hi there, u rock".to_string();
        ai.replace_synonyms(&mut string, 1);
        assert_eq!(string, "hello there, you rock");
        // Whole words only; context must overlap.
        let mut string = "history yeah".to_string();
        ai.replace_synonyms(&mut string, 1);
        assert_eq!(string, "history yeah");
        ai.replace_synonyms(&mut string, 16);
        assert_eq!(string, "history yes");
        // Reply form scans word by word.
        let mut string = "yeah hi!".to_string();
        ai.replace_reply_synonyms(&mut string, 17);
        assert_eq!(string, "yes hello!");
        let mut string = "hello there".to_string();
        ai.replace_reply_synonyms(&mut string, 17);
        assert_eq!(string, "hello there");
    }

    #[test]
    fn weighted_synonyms_draw_per_overlapping_list() {
        let (ai, _loader, _vars) = setup_ai();
        // No overlapping context: no draw.
        let mut rng = BotRng::new(5);
        let mut string = "hello".to_string();
        ai.replace_weighted_synonyms(&mut string, 2, &mut rng);
        assert_eq!(rng.state(), BotRng::new(5).state());
        // Overlapping context draws even with no synonym present.
        ai.replace_weighted_synonyms(&mut string, 1, &mut rng);
        assert_ne!(rng.state(), BotRng::new(5).state());
        // Every synonym word becomes the one chosen replacement.
        let mut outcomes = Vec::new();
        for seed in 0..200 {
            let mut rng = BotRng::new(seed);
            let mut string = "hello hi hey".to_string();
            ai.replace_weighted_synonyms(&mut string, 1, &mut rng);
            let words: Vec<&str> = string.split(' ').collect();
            assert!(words[0] == words[1] && words[1] == words[2], "{string}");
            if !outcomes.contains(&string) {
                outcomes.push(string);
            }
        }
        assert_eq!(outcomes.len(), 3, "outcomes: {:?}", outcomes);
    }

    #[test]
    fn find_match_templates_and_variables() {
        let (ai, _loader, _vars) = setup_ai();
        let match_ = ai.find_match("kill Bob with rail\n", 2).unwrap();
        assert_eq!((match_.ty, match_.subtype), (3, 4));
        assert_eq!(match_.variable(0, 256), "Bob");
        assert_eq!(match_.variable(1, 256), "rail");
        // BotMatchVariable size cap: size - 1 bytes.
        assert_eq!(match_.variable(0, 3), "Bo");
        assert_eq!(match_.variable(9, 256), "");
        let match_ = ai.find_match("Bob died", 2).unwrap();
        assert_eq!(match_.ty, 5);
        assert_eq!(match_.variable(0, 256), "Bob");
        // Context must overlap; trailing text must be consumed.
        assert!(ai.find_match("kill Bob with rail", 4).is_none());
        assert!(ai.find_match("hi there", 4).is_none());
        assert!(ai.find_match("hi", 4).is_some());
    }

    #[test]
    fn match_variable_offset_wraps_as_char() {
        let mut loader = loader(&[(
            "match.c",
            &format!("1 {{ \"{}\" , 0 = (1, 1); }}", "a".repeat(130)),
        )]);
        let templates = load_match_templates_from_file(&mut loader, "match.c")
            .unwrap()
            .unwrap();
        let mut ai = ChatAi::new();
        ai.match_templates = templates;
        let text = format!("{}Bob", "a".repeat(130));
        let match_ = ai.find_match(&text, 1).unwrap();
        // Offset 130 stored in a C char wraps negative: unset.
        assert_eq!(match_.variables[0].offset, -126);
        assert_eq!(match_.variable(0, 256), "");
    }

    #[test]
    fn initial_chat_choose_recent_and_vars() {
        let (mut ai, mut loader, vars) = setup_ai();
        let mut state = ChatState::new();
        assert!(ai.load_chat_file(&mut state, &mut loader, &vars, "crash_c.c", "CRASH"));
        assert_eq!(state.num_initial_chats("game_enter"), 2);
        assert_eq!(state.num_initial_chats("nope"), 0);
        let mut rng = BotRng::new(3);
        ai.initial_chat(&mut state, "game_enter", 0, &vars0("Bob"), 0.0, &mut rng);
        let first = state.get_chat_message(256);
        ai.initial_chat(&mut state, "game_enter", 0, &vars0("Bob"), 0.0, &mut rng);
        let second = state.get_chat_message(256);
        // Both lines used once before either repeats.
        let mut pair = vec![first, second];
        pair.sort();
        assert_eq!(pair, vec!["hello Bob".to_string(), "hey".to_string()]);
        // Both recent now: least recently used, first in list
        // order on the tie ("hey" is stored first).
        ai.initial_chat(&mut state, "game_enter", 0, &vars0("Bob"), 0.0, &mut rng);
        assert_eq!(state.get_chat_message(256), "hey");
        // Unknown type leaves the message untouched.
        ai.initial_chat(&mut state, "nope", 0, &NO_VARS, 100.0, &mut rng);
        assert_eq!(state.chat_length(), 0);
        // Random-string expansion in a line, with the variable
        // substituted inside the random string too.
        let mut outcomes = Vec::new();
        for seed in 0..100 {
            let mut state = ChatState::new();
            let mut vars = LibVars::new();
            vars.set("bot_reloadcharacters", "1");
            assert!(ai.load_chat_file(&mut state, &mut loader, &vars, "crash_c.c", "crash"));
            let mut rng = BotRng::new(seed);
            ai.initial_chat(&mut state, "death", 0, &vars0("Bob"), 0.0, &mut rng);
            let message = state.get_chat_message(256);
            if !outcomes.contains(&message) {
                outcomes.push(message);
            }
        }
        outcomes.sort();
        assert_eq!(
            outcomes,
            vec!["hello there".to_string(), "hi Bob!".to_string()]
        );
    }

    #[test]
    fn initial_chat_cache_sharing_and_reload() {
        let (mut ai, mut loader, vars) = setup_ai();
        let mut one = ChatState::new();
        let mut two = ChatState::new();
        assert!(ai.load_chat_file(&mut one, &mut loader, &vars, "crash_c.c", "crash"));
        assert!(ai.load_chat_file(&mut two, &mut loader, &vars, "crash_c.c", "crash"));
        // Cached: one shared InitialChat, recent-times included.
        assert!(Rc::ptr_eq(
            one.chat.as_ref().unwrap(),
            two.chat.as_ref().unwrap()
        ));
        // bot_reloadcharacters: a fresh copy per bot.
        let mut reload_vars = LibVars::new();
        reload_vars.set("bot_reloadcharacters", "1");
        assert!(ai.load_chat_file(&mut two, &mut loader, &reload_vars, "crash_c.c", "crash"));
        assert!(!Rc::ptr_eq(
            one.chat.as_ref().unwrap(),
            two.chat.as_ref().unwrap()
        ));
        // Missing chat name fails and clears the previous file.
        assert!(!ai.load_chat_file(&mut one, &mut loader, &vars, "crash_c.c", "nope"));
        assert!(!one.has_chat_file());
    }

    #[test]
    fn load_chat_file_for_character() {
        let (mut ai, mut loader, vars) = setup_ai();
        let mut character = Character::new("crash_c.c", 5.0);
        character.set(
            CHARACTERISTIC_CHAT_FILE,
            Characteristic::String("crash_c.c".to_string()),
        );
        character.set(
            CHARACTERISTIC_CHAT_NAME,
            Characteristic::String("crash".to_string()),
        );
        character.set(
            CHARACTERISTIC_GENDER,
            Characteristic::String("female".to_string()),
        );
        let mut state = ChatState::new();
        assert!(ai.load_chat_file_for_character(&mut state, &mut loader, &vars, &character));
        assert_eq!(state.gender(), CHAT_GENDERFEMALE);
        assert!(state.has_chat_file());
    }

    #[test]
    fn reply_chat_keys_and_priority() {
        let (mut ai, _loader, _vars) = setup_ai();
        let mut rng = BotRng::new(11);
        let mut reply = |ai: &mut ChatAi, name: &str, gender: i32, message: &str| {
            let mut state = ChatState::new();
            state.set_name(name, 3);
            state.set_gender(gender);
            assert!(ai.reply_chat(&mut state, message, 0, 0, &NO_VARS, 1000.0, &mut rng));
            state.get_chat_message(256)
        };
        // Botnames & key: only for the named bots.
        assert_eq!(
            reply(&mut ai, "Crash", CHAT_GENDERLESS, "hello"),
            "botname hello"
        );
        // !bye entry (3) beats plain (1) when bye is absent...
        assert_eq!(
            reply(&mut ai, "Zed", CHAT_GENDERLESS, "hello"),
            "not bye hello"
        );
        // ...and is disqualified when bye is present.
        assert_eq!(
            reply(&mut ai, "Zed", CHAT_GENDERLESS, "hello bye"),
            "plain hello"
        );
        // Gender key (4) beats !bye (3).
        assert_eq!(
            reply(&mut ai, "Zed", CHAT_GENDERFEMALE, "hello"),
            "lady hello"
        );
        // &name key (5): name must be in the message.
        assert_eq!(
            reply(&mut ai, "Zed", CHAT_GENDERLESS, "Zed hello"),
            "named hello"
        );
        // Template key captures variable 0.
        assert_eq!(
            reply(&mut ai, "Zed", CHAT_GENDERLESS, "my name is Bob"),
            "nice to meet you Bob"
        );
        // No key matches: false, message untouched.
        let mut state = ChatState::new();
        state.set_name("Zed", 3);
        assert!(!ai.reply_chat(&mut state, "unrelated", 0, 0, &NO_VARS, 1000.0, &mut rng));
        assert_eq!(state.chat_length(), 0);
        // Caller vars overwrite matched variables.
        let mut state = ChatState::new();
        state.set_name("Zed", 3);
        assert!(ai.reply_chat(
            &mut state,
            "my name is Bob",
            0,
            0,
            &vars0("Alice"),
            1000.0,
            &mut rng
        ));
        assert_eq!(state.get_chat_message(256), "nice to meet you Alice");
    }

    #[test]
    fn reply_priority_truncates_best_to_int() {
        // List order is reverse file order: the 0.9 entry is
        // tried first and sets bestpriority to (int)0.9 = 0, so
        // the 0.5 entry still beats it. Lower priority wins.
        let mut loader = loader(&[(
            "rchat.c",
            r#"["a"] = 0.5 { "low"; } ["a"] = 0.9 { "high"; }"#,
        )]);
        let mut ai = ChatAi::new();
        ai.reply_chats = load_reply_chats_from_file(&mut loader, "rchat.c")
            .unwrap()
            .unwrap();
        let mut state = ChatState::new();
        let mut rng = BotRng::new(1);
        assert!(ai.reply_chat(&mut state, "a", 0, 0, &NO_VARS, 0.0, &mut rng));
        assert_eq!(state.get_chat_message(256), "low");
    }

    #[test]
    fn reply_selection_recent_quirk() {
        let mut loader = loader(&[("rchat.c", r#"["a"] = 1 { "one"; "two"; "three"; }"#)]);
        let mut ai = ChatAi::new();
        ai.reply_chats = load_reply_chats_from_file(&mut loader, "rchat.c")
            .unwrap()
            .unwrap();
        // Stored order is three, two, one. Mark "three" recent.
        ai.reply_chats[0].messages[0].time = 100.0;
        let mut outcomes = Vec::new();
        for seed in 0..200 {
            let mut state = ChatState::new();
            let mut rng = BotRng::new(seed);
            assert!(ai.reply_chat(&mut state, "a", 0, 0, &NO_VARS, 0.0, &mut rng));
            let message = state.get_chat_message(256);
            if !outcomes.contains(&message) {
                outcomes.push(message);
            }
            // Undo the recent marking of whichever was picked.
            for message in &mut ai.reply_chats[0].messages {
                if message.message != "three" {
                    message.time = -40.0;
                }
            }
        }
        outcomes.sort();
        // "three" is recent yet picked when the counter starts
        // at 0 (decrement-before-check); "one" is unreachable
        // because the counter range is the eligible count.
        assert_eq!(outcomes, vec!["three".to_string(), "two".to_string()]);
        // All recent: still replies, with the first stored line.
        for message in &mut ai.reply_chats[0].messages {
            message.time = 100.0;
        }
        let mut state = ChatState::new();
        assert!(ai.reply_chat(&mut state, "a", 0, 0, &NO_VARS, 0.0, &mut BotRng::new(1)));
        assert_eq!(state.get_chat_message(256), "three");
        // Reset clears recent-times to 0.
        ai.reset_reply_times();
        assert!(
            ai.reply_chats[0]
                .messages
                .iter()
                .all(|message| message.time == 0.0)
        );
    }

    #[test]
    fn expand_and_construct() {
        let (ai, _loader, _vars) = setup_ai();
        let mut rng = BotRng::new(2);
        // Nested random strings expand over multiple passes.
        let match_ = BotMatch::new("");
        let encoded = format!("{}router{}", ESCAPE_CHAR, ESCAPE_CHAR);
        assert_eq!(
            ai.construct_chat_message(&encoded, 0, &match_, 0, false, &mut rng),
            "deep"
        );
        // Self-referential random stops at the 10-pass cap.
        let encoded = format!("{}rselfish{}", ESCAPE_CHAR, ESCAPE_CHAR);
        let output = ai.construct_chat_message(&encoded, 0, &match_, 0, false, &mut rng);
        assert!(output.contains(ESCAPE_CHAR), "output: {:?}", output);
        // Unknown random name: partial output, no expansion.
        let encoded = format!("hi {}rnope{} there", ESCAPE_CHAR, ESCAPE_CHAR);
        let (output, expansion) = ai.expand_chat_message(&encoded, 0, &match_, 0, false, &mut rng);
        assert_eq!((output.as_str(), expansion), ("hi ", false));
        // Variable 8 is out of range (C reads past the array).
        let encoded = format!("{}v8{}", ESCAPE_CHAR, ESCAPE_CHAR);
        let (output, _) = ai.expand_chat_message(&encoded, 0, &match_, 0, false, &mut rng);
        assert_eq!(output, "");
        // Unset variable (offset -1) expands to nothing.
        let mut match_ = BotMatch::new("Bob");
        match_.variables[0].offset = -1;
        let encoded = format!("hi {}v0{}!", ESCAPE_CHAR, ESCAPE_CHAR);
        let (output, _) = ai.expand_chat_message(&encoded, 0, &match_, 0, false, &mut rng);
        assert_eq!(output, "hi !");
        // Invalid escape outputs the following character.
        let encoded = format!("{}xhi", ESCAPE_CHAR);
        let (output, _) = ai.expand_chat_message(&encoded, 0, &match_, 0, false, &mut rng);
        assert_eq!(output, "xhi");
    }

    #[test]
    fn enter_chat_commands() {
        let mut state = ChatState::new();
        assert!(state.enter_chat(0, CHAT_ALL).is_none());
        state.chat_message = "hi ~there".to_string();
        assert_eq!(state.chat_length(), 9);
        assert_eq!(state.enter_chat(0, CHAT_ALL).unwrap().0, "say hi there");
        state.chat_message = "team msg".to_string();
        assert_eq!(
            state.enter_chat(0, CHAT_TEAM).unwrap().0,
            "say_team team msg"
        );
        state.chat_message = "psst".to_string();
        assert_eq!(state.enter_chat(7, CHAT_TELL).unwrap().0, "tell 7 psst");
        // Unknown sendto is CHAT_ALL, as in C's default case.
        state.chat_message = "all".to_string();
        assert_eq!(state.enter_chat(0, 99).unwrap().0, "say all");
        assert_eq!(state.chat_length(), 0);
    }

    #[test]
    fn parser_errors_and_quoted_keywords() {
        // Synonym list with one entry.
        let mut files = loader(&[("syn.c", r#"1 { [("only", 1)] }"#)]);
        assert!(load_synonyms_from_file(&mut files, "syn.c").is_err());
        // Empty synonym string.
        let mut files = loader(&[("syn.c", r#"1 { [("", 1), ("x", 1)] }"#)]);
        assert!(load_synonyms_from_file(&mut files, "syn.c").is_err());
        // Adjacent match variables.
        let mut files = loader(&[("match.c", "1 { 0, 1 = (1, 1); }")]);
        assert!(load_match_templates_from_file(&mut files, "match.c").is_err());
        // Negative match variable (C accepts, then reads OOB).
        let mut files = loader(&[("match.c", "1 { -1, \"x\" = (1, 1); }")]);
        assert!(load_match_templates_from_file(&mut files, "match.c").is_err());
        // Quoted "name" is a string key, not the name key.
        let mut files = loader(&[("rchat.c", r#"["name"] = 1 { "x"; }"#)]);
        let reply_chats = load_reply_chats_from_file(&mut files, "rchat.c")
            .unwrap()
            .unwrap();
        assert_eq!(reply_chats[0].keys[0].flags, RCKFL_STRING);
        // Missing files are Ok(None), not errors.
        let mut files = loader(&[]);
        assert_eq!(load_synonyms_from_file(&mut files, "syn.c").unwrap(), None);
        // Chat type name truncates to 31 bytes.
        let ichat = format!("chat \"x\" {{ type \"{}\" {{ \"hi\"; }} }}", "t".repeat(40));
        let mut files = loader(&[("x_c.c", &ichat)]);
        let chat = load_initial_chat_from_file(&mut files, "x_c.c", "x")
            .unwrap()
            .unwrap();
        assert_eq!(chat.types[0].name.len(), 31);
    }
}
