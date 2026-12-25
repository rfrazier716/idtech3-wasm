//! Bot characters (`be_ai_char.c`): characteristic files, skill
//! selection, interpolation between skills, and the cached handle
//! table.
//!
//! A character file holds `skill N { index value ... }` blocks.
//! Skills 1, 4, and 5 are expected in the file; any other skill in
//! [1, 5] is interpolated between the bracketing pair (1-4 below 4,
//! 4-5 above), float characteristics only. Missing characteristics
//! are filled from `bots/default_c.c`.
//!
//! Exact quirks preserved: the parser accepts characteristic index
//! 80 (`index > MAX_CHARACTERISTICS` is the reject test,
//! `be_ai_char.c:266`) even though every accessor rejects
//! `index >= MAX_CHARACTERISTICS` (`be_ai_char.c:623`), so index 80
//! parses and is then unreachable; interpolation drops a float that
//! only one side has and takes integers/strings from the lower
//! skill (`be_ai_char.c:542-558`).

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use script::{FileLoader, GlobalDefines, Source, TokenType};

use crate::config::{ConfigError, Reader, TT_FLOAT, TT_INTEGER};

/// `MAX_CHARACTERISTICS` (`be_ai_char.c:47`).
pub const MAX_CHARACTERISTICS: usize = 80;
/// `DEFAULT_CHARACTER` (`be_ai_char.c:53`).
pub const DEFAULT_CHARACTER: &str = "bots/default_c.c";
/// `MAX_CLIENTS` (`q_shared.h:1082`); character handles run
/// 1..=MAX_CLIENTS.
pub const MAX_CLIENTS: usize = 64;

/// One characteristic value: `CT_INTEGER` / `CT_FLOAT` / `CT_STRING`
/// (`be_ai_char.c:49-51`).
#[derive(Clone, Debug, PartialEq)]
pub enum Characteristic {
    Integer(i32),
    Float(f32),
    String(String),
}

/// A loaded bot character, C `bot_character_t` (`be_ai_char.c:70`).
///
/// Storage has MAX_CHARACTERISTICS + 1 slots because the C
/// allocation is `sizeof(bot_character_t)` (which already contains
/// `c[1]`) plus `MAX_CHARACTERISTICS` more (`be_ai_char.c:228`), and
/// the parser's range test lets index 80 through. Accessors reject
/// index 80 exactly as C does.
#[derive(Clone, Debug, PartialEq)]
pub struct Character {
    filename: String,
    skill: f32,
    values: [Option<Characteristic>; MAX_CHARACTERISTICS + 1],
}

impl Character {
    pub fn new(filename: &str, skill: f32) -> Character {
        Character {
            filename: filename.to_string(),
            skill,
            values: core::array::from_fn(|_| None),
        }
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn skill(&self) -> f32 {
        self.skill
    }

    /// Raw slot, including the unreachable index 80. `None` for an
    /// unset characteristic or an out-of-storage index.
    pub fn raw(&self, index: i32) -> Option<&Characteristic> {
        if index < 0 {
            return None;
        }
        self.values.get(index as usize).and_then(|v| v.as_ref())
    }

    pub fn set(&mut self, index: i32, value: Characteristic) {
        if index >= 0 && (index as usize) < self.values.len() {
            self.values[index as usize] = Some(value);
        }
    }

    /// `CheckCharacteristicIndex` (`be_ai_char.c:617`) as a lookup:
    /// index must be in [0, MAX_CHARACTERISTICS) and initialized.
    pub fn characteristic(&self, index: i32) -> Option<&Characteristic> {
        if index < 0 || index >= MAX_CHARACTERISTICS as i32 {
            return None;
        }
        self.values[index as usize].as_ref()
    }

    /// `Characteristic_Float` (`be_ai_char.c:641`): integers convert,
    /// strings and missing indices return 0.
    pub fn float(&self, index: i32) -> f32 {
        match self.characteristic(index) {
            Some(Characteristic::Integer(i)) => *i as f32,
            Some(Characteristic::Float(f)) => *f,
            _ => 0.0,
        }
    }

    /// `Characteristic_BFloat` (`be_ai_char.c:673`): `min > max`
    /// returns 0 rather than clamping.
    pub fn bounded_float(&self, index: i32, min: f32, max: f32) -> f32 {
        if min > max {
            return 0.0;
        }
        let value = self.float(index);
        if value < min {
            min
        } else if value > max {
            max
        } else {
            value
        }
    }

    /// `Characteristic_Integer` (`be_ai_char.c:696`): floats truncate
    /// toward zero, strings and missing indices return 0.
    pub fn integer(&self, index: i32) -> i32 {
        match self.characteristic(index) {
            Some(Characteristic::Integer(i)) => *i,
            Some(Characteristic::Float(f)) => *f as i32,
            _ => 0,
        }
    }

    /// `Characteristic_BInteger` (`be_ai_char.c:727`).
    pub fn bounded_integer(&self, index: i32, min: i32, max: i32) -> i32 {
        if min > max {
            return 0;
        }
        let value = self.integer(index);
        if value < min {
            min
        } else if value > max {
            max
        } else {
            value
        }
    }

    /// `Characteristic_String` (`be_ai_char.c:750`): `None` when the
    /// characteristic is missing or not a string (C leaves the
    /// caller's buffer untouched in those cases).
    pub fn string(&self, index: i32) -> Option<&str> {
        match self.characteristic(index) {
            Some(Characteristic::String(s)) => Some(s),
            _ => None,
        }
    }

    /// `BotDefaultCharacteristics` (`be_ai_char.c:180`): fill unset
    /// slots from the default character. Only indices
    /// [0, MAX_CHARACTERISTICS) are considered, so a default at
    /// index 80 never propagates.
    pub fn apply_defaults(&mut self, default: &Character) {
        for i in 0..MAX_CHARACTERISTICS {
            if self.values[i].is_none() {
                self.values[i] = default.values[i].clone();
            }
        }
    }

    /// `BotInterpolateCharacters` (`be_ai_char.c:516`) as a value:
    /// `scale = (desired - self.skill) / (other.skill - self.skill)`;
    /// float/float pairs interpolate, integers and strings come from
    /// `self`, everything else (including a float only one side has)
    /// is dropped. The filename comes from `self`, the skill is the
    /// desired skill. Equal skills divide by zero, as in C.
    pub fn interpolate(&self, other: &Character, desired_skill: f32) -> Character {
        let mut out = Character::new(&self.filename, desired_skill);
        let scale = (desired_skill - self.skill) / (other.skill - self.skill);
        for i in 0..MAX_CHARACTERISTICS {
            out.values[i] = match (&self.values[i], &other.values[i]) {
                (Some(Characteristic::Float(a)), Some(Characteristic::Float(b))) => {
                    Some(Characteristic::Float(a + (b - a) * scale))
                }
                (Some(Characteristic::Integer(a)), _) => Some(Characteristic::Integer(*a)),
                (Some(Characteristic::String(s)), _) => Some(Characteristic::String(s.clone())),
                _ => None,
            };
        }
        out
    }
}

/// `BotLoadCharacterFromFile` (`be_ai_char.c:212`): parse one
/// `skill` block from an already-open script source.
///
/// `skill < 0` takes the first block in the file; otherwise the
/// block whose integer skill equals `skill`. `Ok(None)` means no
/// matching block (C returns NULL after scanning the whole file);
/// `Err` is a parse failure (also NULL in C, distinguished here).
/// Parsing stops at the end of the matched block; later blocks are
/// not read.
pub fn parse_character(
    source: &mut Source,
    loader: &mut dyn FileLoader,
    filename: &str,
    skill: i32,
) -> Result<Option<Character>, ConfigError> {
    let mut reader = Reader::new(source, loader);
    let mut ch = Character::new(filename, 0.0);
    let mut found = false;
    while let Some(token) = reader.next() {
        if token.text != "skill" {
            return Err(reader.error(format!("unknown definition {}", token.text)));
        }
        let skill_token = reader.expect_type(TokenType::Number, 0)?;
        reader.expect_str("{")?;
        if skill < 0 || skill_token.int_value == skill {
            found = true;
            ch.skill = skill_token.int_value as f32;
            loop {
                let token = reader.expect_any()?;
                if token.text == "}" {
                    break;
                }
                if token.ty != TokenType::Number || token.subtype & TT_INTEGER == 0 {
                    return Err(
                        reader.error(format!("expected integer index, found {}", token.text))
                    );
                }
                let index = token.int_value;
                // C rejects index > MAX_CHARACTERISTICS, so 80 is
                // accepted here and unreachable through accessors.
                if index < 0 || index > MAX_CHARACTERISTICS as i32 {
                    return Err(reader.error(format!(
                        "characteristic index out of range [0, {}]",
                        MAX_CHARACTERISTICS
                    )));
                }
                if ch.values[index as usize].is_some() {
                    return Err(
                        reader.error(format!("characteristic {} already initialized", index))
                    );
                }
                let value = reader.expect_any()?;
                ch.values[index as usize] = Some(match value.ty {
                    TokenType::Number => {
                        if value.subtype & TT_FLOAT != 0 {
                            Characteristic::Float(value.float_value)
                        } else {
                            Characteristic::Integer(value.int_value)
                        }
                    }
                    // The script crate's guest token text already
                    // has the quotes stripped, as PC_ReadToken
                    // leaves them for StripDoubleQuotes in C.
                    TokenType::String => Characteristic::String(value.text),
                    _ => {
                        return Err(reader.error(format!(
                            "expected integer, float or string, found {}",
                            value.text
                        )));
                    }
                });
            }
            break;
        } else {
            // Skip the whole block, counting nested braces
            // (be_ai_char.c:322-334).
            let mut indent = 1;
            while indent > 0 {
                let token = reader.expect_any()?;
                if token.text == "{" {
                    indent += 1;
                } else if token.text == "}" {
                    indent -= 1;
                }
            }
        }
    }
    Ok(if found { Some(ch) } else { None })
}

/// Load and parse a character file through the caller's loader.
/// A missing file is `Ok(None)`, matching the C NULL return
/// (`be_ai_char.c:223-227`).
pub fn load_character_from_file(
    loader: &mut dyn FileLoader,
    filename: &str,
    skill: i32,
) -> Result<Option<Character>, ConfigError> {
    let globals = GlobalDefines::new();
    let mut source = match Source::load(loader, filename, &globals) {
        Ok(source) => source,
        Err(script::Error::NotFound { .. }) => return Ok(None),
        Err(e) => {
            return Err(ConfigError {
                filename: filename.to_string(),
                line: 0,
                message: format!("{:?}", e),
            });
        }
    };
    parse_character(&mut source, loader, filename, skill)
}

/// The cached character table, C `botcharacters[MAX_CLIENTS + 1]`
/// (`be_ai_char.c:77`) as an owned value. Handles are 1..=MAX_CLIENTS;
/// 0 is failure, as in C.
pub struct CharacterCache {
    slots: Vec<Option<Character>>,
}

impl Default for CharacterCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CharacterCache {
    pub fn new() -> CharacterCache {
        CharacterCache {
            slots: vec![None; MAX_CLIENTS + 1],
        }
    }

    pub fn get(&self, handle: i32) -> Option<&Character> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.slots[handle as usize].as_ref()
    }

    fn free_slot(&self) -> Option<usize> {
        (1..=MAX_CLIENTS).find(|&h| self.slots[h].is_none())
    }

    /// `BotFindCachedCharacter` (`be_ai_char.c:362`): exact filename
    /// match, and either any skill (`skill < 0`) or
    /// `|cached.skill - skill| < 0.01`.
    pub fn find_cached(&self, filename: &str, skill: f32) -> i32 {
        for (handle, slot) in self.slots.iter().enumerate().skip(1) {
            if let Some(ch) = slot
                && ch.filename == filename
                && (skill < 0.0 || (ch.skill - skill).abs() < 0.01)
            {
                return handle as i32;
            }
        }
        0
    }

    /// `BotLoadCachedCharacter` (`be_ai_char.c:383`) with its full
    /// fallback chain: cached exact skill, file exact skill, cached
    /// default exact, default exact, cached file any skill, file
    /// any skill, cached default any, default any. `reload` skips
    /// every cache lookup (the `bot_reloadcharacters` libvar in C)
    /// but the fresh character is still cached in a new slot.
    ///
    /// The free-slot search runs before any cache lookup, so a full
    /// table returns 0 even for a cached character
    /// (`be_ai_char.c:394-398`). Parse and load failures collapse to
    /// the next fallback, as C's NULL returns do.
    pub fn load_cached(
        &mut self,
        loader: &mut dyn FileLoader,
        filename: &str,
        skill: f32,
        reload: bool,
    ) -> i32 {
        let Some(handle) = self.free_slot() else {
            return 0;
        };
        if !reload {
            let cached = self.find_cached(filename, skill);
            if cached != 0 {
                return cached;
            }
        }
        let intskill = (skill + 0.5) as i32;
        // (file, skill-to-load, cached-lookup-skill) in C order.
        let attempts: [(&str, i32, f32); 4] = [
            (filename, intskill, skill),
            (DEFAULT_CHARACTER, intskill, skill),
            (filename, -1, -1.0),
            (DEFAULT_CHARACTER, -1, -1.0),
        ];
        for (i, &(file, load_skill, cached_skill)) in attempts.iter().enumerate() {
            if i > 0 && !reload {
                let cached = self.find_cached(file, cached_skill);
                if cached != 0 {
                    return cached;
                }
            }
            if let Ok(Some(ch)) = load_character_from_file(loader, file, load_skill) {
                self.slots[handle] = Some(ch);
                return handle as i32;
            }
        }
        0
    }

    /// `BotLoadCharacterSkill` (`be_ai_char.c:496`): load the
    /// default character first (never reloaded), then the requested
    /// one, and fill missing characteristics from the default.
    pub fn load_character_skill(
        &mut self,
        loader: &mut dyn FileLoader,
        filename: &str,
        skill: f32,
        reload_characters: bool,
    ) -> i32 {
        let default_handle = self.load_cached(loader, DEFAULT_CHARACTER, skill, false);
        let handle = self.load_cached(loader, filename, skill, reload_characters);
        if default_handle != 0 && handle != 0 && default_handle != handle {
            let default = self.slots[default_handle as usize].clone();
            if let (Some(default), Some(ch)) = (default, &mut self.slots[handle as usize]) {
                ch.apply_defaults(&default);
            }
        }
        handle
    }

    /// `BotLoadCharacter` (`be_ai_char.c:568`): clamp skill to
    /// [1, 5]; skills 1, 4, 5 load directly; anything else
    /// interpolates between 1-4 (below 4) or 4-5 (above 4) and
    /// caches the interpolated character under the desired skill.
    /// The cached-interpolation lookup runs even when
    /// `reload_characters` is set (`be_ai_char.c:581` has no reload
    /// test), so a reloaded interpolated skill can still come from
    /// cache.
    pub fn load_character(
        &mut self,
        loader: &mut dyn FileLoader,
        filename: &str,
        skill: f32,
        reload_characters: bool,
    ) -> i32 {
        let skill = skill.clamp(1.0, 5.0);
        if skill == 1.0 || skill == 4.0 || skill == 5.0 {
            return self.load_character_skill(loader, filename, skill, reload_characters);
        }
        let cached = self.find_cached(filename, skill);
        if cached != 0 {
            return cached;
        }
        let (low, high) = if skill < 4.0 { (1.0, 4.0) } else { (4.0, 5.0) };
        let first = self.load_character_skill(loader, filename, low, reload_characters);
        if first == 0 {
            return 0;
        }
        let second = self.load_character_skill(loader, filename, high, reload_characters);
        if second == 0 {
            return first;
        }
        let Some(handle) = self.free_slot() else {
            return 0;
        };
        let interpolated = {
            let ch1 = self.slots[first as usize].as_ref().unwrap();
            let ch2 = self.slots[second as usize].as_ref().unwrap();
            ch1.interpolate(ch2, skill)
        };
        self.slots[handle] = Some(interpolated);
        handle as i32
    }

    /// `BotFreeCharacter` (`be_ai_char.c:169`): a no-op unless
    /// `bot_reloadcharacters` is set.
    pub fn free(&mut self, handle: i32, reload_characters: bool) {
        if reload_characters {
            self.free2(handle);
        }
    }

    /// `BotFreeCharacter2` (`be_ai_char.c:147`).
    pub fn free2(&mut self, handle: i32) {
        if handle > 0 && handle <= MAX_CLIENTS as i32 {
            self.slots[handle as usize] = None;
        }
    }

    /// `BotShutdownCharacters` (`be_ai_char.c:774`).
    pub fn shutdown(&mut self) {
        self.slots.fill(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    struct MapLoader(BTreeMap<String, Vec<u8>>);
    impl FileLoader for MapLoader {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            self.0.get(filename).cloned()
        }
    }

    fn loader(files: &[(&str, &str)]) -> MapLoader {
        MapLoader(
            files
                .iter()
                .map(|(n, c)| (n.to_string(), c.as_bytes().to_vec()))
                .collect(),
        )
    }

    const CHARFILE: &str = "\
skill 1
{
    0 \"sarge\"
    2 0.25
    6 1.0
    40 7
    41 2.5
}
skill 4
{
    0 \"sarge\"
    2 0.85
    6 0.4
    40 9
}
skill 5
{
    0 \"sarge\"
    2 1.0
    6 0.25
    40 10
}
";

    const DEFAULTFILE: &str = "\
skill 1 { 0 \"default\" 2 0.1 3 \"bots/default_w.c\" 6 2.0 }
skill 4 { 0 \"default\" 2 0.5 3 \"bots/default_w.c\" 6 1.0 }
skill 5 { 0 \"default\" 2 0.9 3 \"bots/default_w.c\" 6 0.5 }
";

    #[test]
    fn parse_selects_skill_block_and_types() {
        // be_ai_char.c:231-317: index/value pairs; TT_FLOAT subtype
        // makes a float, other numbers integers, strings strings.
        let mut l = loader(&[("bots/sarge_c.c", CHARFILE)]);
        let ch = load_character_from_file(&mut l, "bots/sarge_c.c", 4)
            .unwrap()
            .unwrap();
        assert_eq!(ch.skill(), 4.0);
        assert_eq!(ch.filename(), "bots/sarge_c.c");
        assert_eq!(ch.string(0), Some("sarge"));
        assert_eq!(ch.float(2), 0.85);
        assert_eq!(ch.raw(40), Some(&Characteristic::Integer(9)));
        // Index 41 only exists in skill 1.
        assert_eq!(ch.raw(41), None);

        // skill < 0 takes the first block (be_ai_char.c:250).
        let ch = load_character_from_file(&mut l, "bots/sarge_c.c", -1)
            .unwrap()
            .unwrap();
        assert_eq!(ch.skill(), 1.0);
        assert_eq!(ch.float(41), 2.5);

        // Missing skill and missing file both yield None
        // (be_ai_char.c:348-353, 223-227).
        assert!(
            load_character_from_file(&mut l, "bots/sarge_c.c", 3)
                .unwrap()
                .is_none()
        );
        assert!(
            load_character_from_file(&mut l, "bots/nope_c.c", 1)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn parse_rejects_duplicates_unknown_and_bad_index() {
        // Duplicate index: be_ai_char.c:274-281.
        let mut l = loader(&[("x", "skill 1 { 2 0.5 2 0.6 }")]);
        assert!(load_character_from_file(&mut l, "x", 1).is_err());
        // Unknown top-level definition: be_ai_char.c:337-344.
        let mut l = loader(&[("x", "character { }")]);
        assert!(load_character_from_file(&mut l, "x", 1).is_err());
        // Index 81 rejected (be_ai_char.c:266: index > 80).
        let mut l = loader(&[("x", "skill 1 { 81 1 }")]);
        assert!(load_character_from_file(&mut l, "x", 1).is_err());
        // Non-integer index rejected (be_ai_char.c:257).
        let mut l = loader(&[("x", "skill 1 { 2.5 1 }")]);
        assert!(load_character_from_file(&mut l, "x", 1).is_err());
    }

    #[test]
    fn index_80_parses_but_is_unreachable() {
        // be_ai_char.c:266 accepts 80; be_ai_char.c:623 rejects it in
        // every accessor. Both halves preserved.
        let mut l = loader(&[("x", "skill 1 { 80 3.5 }")]);
        let ch = load_character_from_file(&mut l, "x", 1).unwrap().unwrap();
        assert_eq!(ch.raw(80), Some(&Characteristic::Float(3.5)));
        assert_eq!(ch.float(80), 0.0);
        assert_eq!(ch.characteristic(80), None);
    }

    #[test]
    fn accessors_convert_and_bound() {
        let mut ch = Character::new("x", 1.0);
        ch.set(2, Characteristic::Float(0.85));
        ch.set(40, Characteristic::Integer(7));
        ch.set(0, Characteristic::String("sarge".to_string()));
        // Characteristic_Float: integer converts, string/missing 0
        // (be_ai_char.c:641-666).
        assert_eq!(ch.float(40), 7.0);
        assert_eq!(ch.float(0), 0.0);
        assert_eq!(ch.float(3), 0.0);
        assert_eq!(ch.float(-1), 0.0);
        // Characteristic_Integer: float truncates (be_ai_char.c:712).
        assert_eq!(ch.integer(2), 0);
        ch.set(2, Characteristic::Float(-1.9));
        assert_eq!(ch.integer(2), -1);
        // Bounded variants clamp; min > max returns 0
        // (be_ai_char.c:680-688, 734-742).
        assert_eq!(ch.bounded_float(40, 0.0, 5.0), 5.0);
        assert_eq!(ch.bounded_float(40, 10.0, 20.0), 10.0);
        assert_eq!(ch.bounded_float(40, 20.0, 10.0), 0.0);
        assert_eq!(ch.bounded_integer(40, 0, 5), 5);
        assert_eq!(ch.bounded_integer(40, 5, 0), 0);
        // String accessor: only strings (be_ai_char.c:750-767).
        assert_eq!(ch.string(0), Some("sarge"));
        assert_eq!(ch.string(40), None);
    }

    #[test]
    fn interpolate_by_skill() {
        // be_ai_char.c:538-547: scale=(desired-ch1)/(ch2-ch1);
        // float pairs lerp, int/string from ch1, one-sided dropped.
        let mut l = loader(&[("bots/sarge_c.c", CHARFILE)]);
        let ch1 = load_character_from_file(&mut l, "bots/sarge_c.c", 1)
            .unwrap()
            .unwrap();
        let ch4 = load_character_from_file(&mut l, "bots/sarge_c.c", 4)
            .unwrap()
            .unwrap();
        // Skill 2.5 between 1 and 4: scale = 1.5/3 = 0.5.
        let mid = ch1.interpolate(&ch4, 2.5);
        assert_eq!(mid.skill(), 2.5);
        assert_eq!(mid.filename(), "bots/sarge_c.c");
        assert_eq!(mid.float(2), 0.25 + (0.85 - 0.25) * 0.5);
        assert_eq!(mid.float(6), 1.0 + (0.4 - 1.0) * 0.5);
        // Integer from ch1, not interpolated (7, not 8).
        assert_eq!(mid.integer(40), 7);
        assert_eq!(mid.string(0), Some("sarge"));
        // 41 is float in ch1 only: dropped.
        assert_eq!(mid.raw(41), None);
    }

    #[test]
    fn apply_defaults_fills_only_missing() {
        // be_ai_char.c:180-205.
        let mut l = loader(&[
            ("bots/sarge_c.c", CHARFILE),
            (DEFAULT_CHARACTER, DEFAULTFILE),
        ]);
        let mut ch = load_character_from_file(&mut l, "bots/sarge_c.c", 4)
            .unwrap()
            .unwrap();
        let default = load_character_from_file(&mut l, DEFAULT_CHARACTER, 4)
            .unwrap()
            .unwrap();
        ch.apply_defaults(&default);
        assert_eq!(ch.float(2), 0.85); // own value kept
        assert_eq!(ch.string(3), Some("bots/default_w.c")); // filled
        assert_eq!(ch.string(0), Some("sarge"));
    }

    #[test]
    fn load_character_interpolates_and_caches() {
        // be_ai_char.c:568-610: skill 2.5 interpolates 1 and 4;
        // the result is cached under skill 2.5.
        let mut l = loader(&[
            ("bots/sarge_c.c", CHARFILE),
            (DEFAULT_CHARACTER, DEFAULTFILE),
        ]);
        let mut cache = CharacterCache::new();
        let h = cache.load_character(&mut l, "bots/sarge_c.c", 2.5, false);
        assert!(h != 0);
        let ch = cache.get(h).unwrap();
        assert_eq!(ch.skill(), 2.5);
        assert_eq!(ch.float(2), 0.25 + (0.85 - 0.25) * 0.5);
        // Default characteristic 3 was filled on both endpoints
        // before interpolation; strings come from the low skill.
        assert_eq!(ch.string(3), Some("bots/default_w.c"));
        // Second load hits the cached interpolation (same handle).
        assert_eq!(
            cache.load_character(&mut l, "bots/sarge_c.c", 2.5, false),
            h
        );
        // Skill clamps to [1, 5] (be_ai_char.c:573-574): 9 -> 5.
        let h5 = cache.load_character(&mut l, "bots/sarge_c.c", 9.0, false);
        assert_eq!(cache.get(h5).unwrap().skill(), 5.0);
        assert_eq!(cache.get(h5).unwrap().float(2), 1.0);
        // 4.5 interpolates 4 and 5 with scale 0.5.
        let h45 = cache.load_character(&mut l, "bots/sarge_c.c", 4.5, false);
        assert_eq!(cache.get(h45).unwrap().float(2), 0.85 + (1.0 - 0.85) * 0.5);
        assert_eq!(cache.get(h45).unwrap().integer(40), 9);
    }

    #[test]
    fn load_cached_fallback_chain() {
        // be_ai_char.c:383-489: unknown file falls back to the
        // default character; a file without the exact skill falls
        // back to the default at that skill before any-skill.
        let mut l = loader(&[
            (DEFAULT_CHARACTER, DEFAULTFILE),
            ("bots/only1_c.c", "skill 1 { 2 0.33 }"),
        ]);
        let mut cache = CharacterCache::new();
        let h = cache.load_cached(&mut l, "bots/missing_c.c", 4.0, false);
        assert!(h != 0);
        assert_eq!(cache.get(h).unwrap().filename(), DEFAULT_CHARACTER);
        assert_eq!(cache.get(h).unwrap().float(2), 0.5);

        // only1 at skill 4: default skill 4 wins over only1 skill 1.
        let h = cache.load_cached(&mut l, "bots/only1_c.c", 4.0, false);
        assert_eq!(cache.get(h).unwrap().filename(), DEFAULT_CHARACTER);

        // Nothing loadable at all: 0.
        let mut empty = loader(&[]);
        let mut cache = CharacterCache::new();
        assert_eq!(cache.load_cached(&mut empty, "bots/x_c.c", 1.0, false), 0);
    }

    #[test]
    fn free_is_reload_gated() {
        // BotFreeCharacter is a no-op without bot_reloadcharacters
        // (be_ai_char.c:169-173).
        let mut l = loader(&[
            ("bots/sarge_c.c", CHARFILE),
            (DEFAULT_CHARACTER, DEFAULTFILE),
        ]);
        let mut cache = CharacterCache::new();
        let h = cache.load_character(&mut l, "bots/sarge_c.c", 1.0, false);
        cache.free(h, false);
        assert!(cache.get(h).is_some());
        cache.free(h, true);
        assert!(cache.get(h).is_none());
        cache.shutdown();
        assert_eq!(cache.find_cached("bots/sarge_c.c", -1.0), 0);
    }
}
