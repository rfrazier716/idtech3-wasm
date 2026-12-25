//! Bot library variables (`l_libvar.c`) and the shared config-file
//! reader the character/weight/weapon parsers build on.
//!
//! All config parsing goes through the script crate
//! ([`script::Source`]); this module only adds the `PC_Expect*`
//! conveniences the C parsers use (`l_precomp.c`) on top of it.
//!
//! Libvar behavior is exact, including `LibVarStringValue`'s quirks:
//! no sign, no exponent, any unexpected character makes the whole
//! value 0, and a trailing `.` reads the string terminator as a
//! digit (`"5."` is 0.2). See the tests for the derived values.

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use script::{FileLoader, Source, Token, TokenType};

/// `TT_FLOAT` subtype bit (`l_script.h:77`). The script crate does
/// not export subtype constants, so the bits the bot parsers test
/// are named here.
pub(crate) const TT_FLOAT: i32 = 0x0800;
/// `TT_INTEGER` subtype bit (`l_script.h:78`).
pub(crate) const TT_INTEGER: i32 = 0x1000;

/// A config parse failure, carrying the C `SourceError` message with
/// the file and line the script source reported.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigError {
    pub filename: String,
    pub line: i32,
    pub message: String,
}

impl core::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "file {}, line {}: {}",
            self.filename, self.line, self.message
        )
    }
}

/// Token reader over a script [`Source`], mirroring the
/// `PC_ReadToken` / `PC_Expect*` / `PC_CheckTokenString` calls the
/// C config parsers make. File access for `#include` goes through
/// the caller's [`FileLoader`], exactly as the script crate intends.
pub(crate) struct Reader<'a> {
    source: &'a mut Source,
    loader: &'a mut dyn FileLoader,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(source: &'a mut Source, loader: &'a mut dyn FileLoader) -> Reader<'a> {
        Reader { source, loader }
    }

    pub(crate) fn error(&self, message: String) -> ConfigError {
        let (filename, line) = self.source.file_and_line();
        ConfigError {
            filename: filename.to_string(),
            line,
            message,
        }
    }

    /// `PC_ReadToken`: `None` at end of file.
    pub(crate) fn next(&mut self) -> Option<Token> {
        self.source.read_token(self.loader)
    }

    /// `PC_ExpectAnyToken` (`l_precomp.c:2867`).
    pub(crate) fn expect_any(&mut self) -> Result<Token, ConfigError> {
        self.next()
            .ok_or_else(|| self.error("couldn't read expected token".to_string()))
    }

    /// `PC_ExpectTokenString` (`l_precomp.c:2790`).
    pub(crate) fn expect_str(&mut self, expected: &str) -> Result<(), ConfigError> {
        match self.next() {
            None => Err(self.error(format!("couldn't find expected {}", expected))),
            Some(t) if t.text != expected => {
                Err(self.error(format!("expected {}, found {}", expected, t.text)))
            }
            Some(_) => Ok(()),
        }
    }

    /// `PC_CheckTokenString` (`l_precomp.c:2885`): consume the token
    /// only if it matches.
    pub(crate) fn check_str(&mut self, expected: &str) -> bool {
        self.source.check_string(self.loader, expected)
    }

    /// `PC_ExpectTokenType` (`l_precomp.c:2813`): for numbers every
    /// bit in `subtype` must be present (`(token.subtype & subtype)
    /// == subtype`, so `subtype == 0` accepts any number).
    pub(crate) fn expect_type(
        &mut self,
        ty: TokenType,
        subtype: i32,
    ) -> Result<Token, ConfigError> {
        let token = match self.next() {
            None => return Err(self.error("couldn't read expected token".to_string())),
            Some(t) => t,
        };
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

/// One library variable, C `libvar_t` (`l_libvar.h`).
#[derive(Clone, Debug, PartialEq)]
pub struct LibVar {
    pub name: String,
    pub string: String,
    pub flags: i32,
    pub modified: bool,
    pub value: f32,
}

/// The `phys_*` movement constants and `rs_*` routing costs with
/// their C defaults, in `AAS_InitSettings` order
/// (`be_aas_move.c:79-114`). These names and values are contract:
/// the game sets them through libvars before botlib setup, and the
/// defaults are the Q3 movement constants.
pub const PHYS_RS_DEFAULTS: &[(&str, &str)] = &[
    ("phys_friction", "6"),
    ("phys_stopspeed", "100"),
    ("phys_gravity", "800"),
    ("phys_waterfriction", "1"),
    ("phys_watergravity", "400"),
    ("phys_maxvelocity", "320"),
    ("phys_maxwalkvelocity", "320"),
    ("phys_maxcrouchvelocity", "100"),
    ("phys_maxswimvelocity", "150"),
    ("phys_walkaccelerate", "10"),
    ("phys_airaccelerate", "1"),
    ("phys_swimaccelerate", "4"),
    ("phys_maxstep", "19"),
    ("phys_maxsteepness", "0.7"),
    ("phys_maxwaterjump", "18"),
    ("phys_maxbarrier", "33"),
    ("phys_jumpvel", "270"),
    ("phys_falldelta5", "40"),
    ("phys_falldelta10", "60"),
    ("rs_waterjump", "400"),
    ("rs_teleport", "50"),
    ("rs_barrierjump", "100"),
    ("rs_startcrouch", "300"),
    ("rs_startgrapple", "500"),
    ("rs_startwalkoffledge", "70"),
    ("rs_startjump", "300"),
    ("rs_rocketjump", "500"),
    ("rs_bfgjump", "500"),
    ("rs_jumppad", "250"),
    ("rs_aircontrolledjumppad", "300"),
    ("rs_funcbob", "300"),
    ("rs_startelevator", "50"),
    ("rs_falldamage5", "300"),
    ("rs_falldamage10", "500"),
    ("rs_maxfallheight", "0"),
    ("rs_maxjumpfallheight", "450"),
];

/// `LibVarStringValue` (`l_libvar.c:45`): botlib's own float parse.
///
/// Exact quirks, all preserved: a leading `-` (or any character
/// other than a digit and the first `.`) returns 0 for the whole
/// string; a second `.` returns 0; and the `.` branch consumes the
/// following character as a fractional digit unconditionally, so a
/// trailing `.` reads the NUL terminator (`"5."` = 5 - 48/10 = 0.2)
/// and `"5.x"` adds `('x' - '0') / 10`.
pub fn string_value(string: &str) -> f32 {
    let bytes = string.as_bytes();
    let mut dotfound: i32 = 0;
    let mut value: f32 = 0.0;
    let mut i = 0usize;
    // C loops while (*string); the byte past the end reads as the
    // NUL terminator, which the '.' branch can consume as a digit.
    while i < bytes.len() {
        let mut c = bytes[i];
        if !c.is_ascii_digit() {
            if dotfound != 0 || c != b'.' {
                return 0.0;
            }
            dotfound = 10;
            i += 1;
            c = bytes.get(i).copied().unwrap_or(0);
        }
        if dotfound != 0 {
            value += (c as i32 - '0' as i32) as f32 / dotfound as f32;
            dotfound *= 10;
        } else {
            value = value * 10.0 + (c as i32 - '0' as i32) as f32;
        }
        i += 1;
    }
    value
}

/// The libvar table, C's global `libvarlist` (`l_libvar.c:37`) as
/// an owned value. Lookup is case-insensitive (`Q_stricmp`,
/// `l_libvar.c:137`).
#[derive(Clone, Debug, Default)]
pub struct LibVars {
    vars: Vec<LibVar>,
}

impl LibVars {
    pub fn new() -> LibVars {
        LibVars::default()
    }

    /// A table with the `phys_*`/`rs_*` defaults materialized, as
    /// after `AAS_InitSettings` (`be_aas_move.c:74`) runs against an
    /// empty table. Creation marks each var modified, as
    /// `LibVar` does (`l_libvar.c:203`). A value the game set
    /// beforehand wins if it is set on this table before the
    /// defaults are applied with [`LibVars::apply_phys_rs_defaults`].
    pub fn with_phys_rs_defaults() -> LibVars {
        let mut vars = LibVars::new();
        vars.apply_phys_rs_defaults();
        vars
    }

    /// Materialize any missing `phys_*`/`rs_*` defaults without
    /// touching values already set (the `LibVarValue(name, default)`
    /// semantics of `AAS_InitSettings`).
    pub fn apply_phys_rs_defaults(&mut self) {
        for &(name, default) in PHYS_RS_DEFAULTS {
            self.var(name, default);
        }
    }

    /// `LibVarDeAllocAll` (`l_libvar.c:114`).
    pub fn clear(&mut self) {
        self.vars.clear();
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.vars
            .iter()
            .position(|v| v.name.eq_ignore_ascii_case(name))
    }

    /// `LibVarGet` (`l_libvar.c:131`).
    pub fn get(&self, name: &str) -> Option<&LibVar> {
        self.position(name).map(|i| &self.vars[i])
    }

    /// `LibVarGetString` (`l_libvar.c:150`): `""` when unset.
    pub fn get_string(&self, name: &str) -> &str {
        self.get(name).map(|v| v.string.as_str()).unwrap_or("")
    }

    /// `LibVarGetValue` (`l_libvar.c:170`): 0 when unset.
    pub fn get_value(&self, name: &str) -> f32 {
        self.get(name).map(|v| v.value).unwrap_or(0.0)
    }

    /// `LibVar` (`l_libvar.c:190`): create with `default` if unset
    /// (marked modified), otherwise return the existing var
    /// untouched.
    pub fn var(&mut self, name: &str, default: &str) -> &LibVar {
        if let Some(i) = self.position(name) {
            return &self.vars[i];
        }
        self.vars.push(LibVar {
            name: name.to_string(),
            string: default.to_string(),
            flags: 0,
            modified: true,
            value: string_value(default),
        });
        self.vars.last().unwrap()
    }

    /// `LibVarString` (`l_libvar.c:213`).
    pub fn string(&mut self, name: &str, default: &str) -> &str {
        &self.var(name, default).string
    }

    /// `LibVarValue` (`l_libvar.c:226`).
    pub fn value(&mut self, name: &str, default: &str) -> f32 {
        self.var(name, default).value
    }

    /// `LibVarSet` (`l_libvar.c:239`): create or replace, always
    /// marked modified. The stored name keeps its original case.
    pub fn set(&mut self, name: &str, value: &str) {
        match self.position(name) {
            Some(i) => {
                self.vars[i].string = value.to_string();
                self.vars[i].value = string_value(value);
                self.vars[i].modified = true;
            }
            None => {
                self.vars.push(LibVar {
                    name: name.to_string(),
                    string: value.to_string(),
                    flags: 0,
                    modified: true,
                    value: string_value(value),
                });
            }
        }
    }

    /// `LibVarChanged` (`l_libvar.c:266`).
    pub fn changed(&self, name: &str) -> bool {
        self.get(name).map(|v| v.modified).unwrap_or(false)
    }

    /// `LibVarSetNotModified` (`l_libvar.c:286`).
    pub fn set_not_modified(&mut self, name: &str) {
        if let Some(i) = self.position(name) {
            self.vars[i].modified = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_value_plain_numbers() {
        // l_libvar.c:45-76: digits accumulate value*10+digit, the
        // fraction adds digit/dotfound with dotfound 10, 100, ...
        assert_eq!(string_value(""), 0.0);
        assert_eq!(string_value("0"), 0.0);
        assert_eq!(string_value("800"), 800.0);
        assert_eq!(string_value("0.7"), 0.7);
        assert_eq!(string_value("1.25"), 1.25);
        assert_eq!(string_value(".5"), 0.5);
        assert_eq!(string_value("007"), 7.0);
    }

    #[test]
    fn string_value_rejects_sign_exponent_and_junk() {
        // l_libvar.c:52-57: any non-digit other than the first '.'
        // returns 0 for the whole string, discarding the prefix.
        assert_eq!(string_value("-5"), 0.0);
        assert_eq!(string_value("+5"), 0.0);
        assert_eq!(string_value("1e3"), 0.0);
        assert_eq!(string_value("12a3"), 0.0);
        assert_eq!(string_value("1.2.3"), 0.0);
        assert_eq!(string_value(" 5"), 0.0);
        assert_eq!(string_value("weapons.c"), 0.0);
    }

    #[test]
    fn string_value_dot_consumes_next_char_as_digit() {
        // l_libvar.c:58-67: after '.', string++ and the new *string
        // is added as (c - '0') / 10 unconditionally. A trailing
        // dot reads the NUL terminator: 5 + (0 - 48) / 10, which in
        // f32 is 0.19999981, not the literal 0.2.
        assert_eq!(string_value("5."), 5.0 + (0 - 48) as f32 / 10.0);
        // "5.x": 5 + ('x' - '0') / 10 = 5 + 72 / 10.
        assert_eq!(string_value("5.x"), 5.0 + 72.0 / 10.0);
        // ".": 0 + (0 - 48) / 10.
        assert_eq!(string_value("."), (0 - 48) as f32 / 10.0);
    }

    #[test]
    fn get_set_and_defaults() {
        let mut vars = LibVars::new();
        // Unset: LibVarGetString "" / LibVarGetValue 0 / not changed
        // (l_libvar.c:150-183, 266-279).
        assert_eq!(vars.get_string("phys_gravity"), "");
        assert_eq!(vars.get_value("phys_gravity"), 0.0);
        assert!(!vars.changed("phys_gravity"));
        assert!(vars.get("phys_gravity").is_none());

        // LibVarValue creates with the default and marks modified
        // (l_libvar.c:190-206); a second default is ignored.
        assert_eq!(vars.value("phys_gravity", "800"), 800.0);
        assert!(vars.changed("phys_gravity"));
        assert_eq!(vars.value("phys_gravity", "400"), 800.0);

        // Lookup is case-insensitive (Q_stricmp, l_libvar.c:137).
        assert_eq!(vars.get_value("PHYS_Gravity"), 800.0);

        // LibVarSet replaces and re-marks modified (l_libvar.c:239).
        vars.set_not_modified("phys_gravity");
        assert!(!vars.changed("phys_gravity"));
        vars.set("Phys_Gravity", "600");
        assert_eq!(vars.get_value("phys_gravity"), 600.0);
        assert_eq!(vars.get_string("phys_gravity"), "600");
        assert!(vars.changed("phys_gravity"));
        // The stored name keeps its creation case.
        assert_eq!(vars.get("phys_gravity").unwrap().name, "phys_gravity");

        // LibVarString creates string vars whose value parses to 0.
        assert_eq!(vars.string("weaponconfig", "weapons.c"), "weapons.c");
        assert_eq!(vars.get_value("weaponconfig"), 0.0);

        vars.clear();
        assert_eq!(vars.get_value("phys_gravity"), 0.0);
    }

    #[test]
    fn phys_rs_defaults_match_aas_init_settings() {
        // be_aas_move.c:79-114, in order.
        assert_eq!(PHYS_RS_DEFAULTS.len(), 36);
        assert_eq!(PHYS_RS_DEFAULTS[0], ("phys_friction", "6"));
        assert_eq!(PHYS_RS_DEFAULTS[2], ("phys_gravity", "800"));
        assert_eq!(PHYS_RS_DEFAULTS[13], ("phys_maxsteepness", "0.7"));
        assert_eq!(PHYS_RS_DEFAULTS[18], ("phys_falldelta10", "60"));
        assert_eq!(PHYS_RS_DEFAULTS[19], ("rs_waterjump", "400"));
        assert_eq!(PHYS_RS_DEFAULTS[35], ("rs_maxjumpfallheight", "450"));

        let vars = LibVars::with_phys_rs_defaults();
        assert_eq!(vars.get_value("phys_jumpvel"), 270.0);
        assert_eq!(vars.get_value("phys_maxsteepness"), 0.7);
        assert_eq!(vars.get_value("rs_rocketjump"), 500.0);
        assert_eq!(vars.get_value("rs_maxfallheight"), 0.0);
        assert_eq!(vars.get_string("rs_teleport"), "50");

        // A game-set value survives applying the defaults.
        let mut vars = LibVars::new();
        vars.set("phys_gravity", "600");
        vars.apply_phys_rs_defaults();
        assert_eq!(vars.get_value("phys_gravity"), 600.0);
        assert_eq!(vars.get_value("rs_jumppad"), 250.0);
    }
}
