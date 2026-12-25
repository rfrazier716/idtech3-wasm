//! Weapon AI (`be_ai_weap.c`): the weapon/projectile config file
//! and best-fight-weapon choice.
//!
//! Choice is purely fuzzy-weight driven: each weapon's weight is
//! looked up by name in the bot's weapon weight config and evaluated
//! against the inventory array, so having the weapon and its ammo
//! enters only through the switch indices the weight file tests
//! (`BotChooseBestFightWeapon`, `be_ai_weap.c:404`). The best weight
//! must be strictly greater than 0 and strictly greater than the
//! incumbent, so ties go to the lower weapon number and an
//! all-zero inventory returns 0.
//!
//! Exact quirks preserved: `numweapons` is the `max_weaponinfo`
//! slot count, not the number defined (`be_ai_weap.c:237`), with
//! undefined slots marked invalid; integer fields reject values
//! outside [-32768, 32767] (`l_struct.c:142`, a short's range for
//! an int field); `BotValidWeaponNumber` accepts
//! `weapon == numweapons` (`be_ai_weap.c:139`), which then reads
//! out of bounds in C and returns `None` here.

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use script::{FileLoader, GlobalDefines, Source, TokenType};

use crate::config::{ConfigError, LibVars, Reader, TT_FLOAT};
use crate::weight::{WeightCache, WeightConfig};

/// `PFL_WINDOWDAMAGE` (`be_ai_weap.h`).
pub const PFL_WINDOWDAMAGE: i32 = 1;
/// `PFL_RETURN` (`be_ai_weap.h`).
pub const PFL_RETURN: i32 = 2;
/// `WFL_FIRERELEASED` (`be_ai_weap.h`).
pub const WFL_FIRERELEASED: i32 = 1;
/// `DAMAGETYPE_IMPACT` (`be_ai_weap.h`).
pub const DAMAGETYPE_IMPACT: i32 = 1;
/// `DAMAGETYPE_RADIAL` (`be_ai_weap.h`).
pub const DAMAGETYPE_RADIAL: i32 = 2;
/// `DAMAGETYPE_VISIBLE` (`be_ai_weap.h`).
pub const DAMAGETYPE_VISIBLE: i32 = 4;

/// `BLERR_NOERROR` (`botlib.h:67`).
pub const BLERR_NOERROR: i32 = 0;
/// `BLERR_CANNOTLOADWEAPONWEIGHTS` (`botlib.h:78`).
pub const BLERR_CANNOTLOADWEAPONWEIGHTS: i32 = 11;
/// `BLERR_CANNOTLOADWEAPONCONFIG` (`botlib.h:79`).
pub const BLERR_CANNOTLOADWEAPONCONFIG: i32 = 12;

/// `MAX_STRINGFIELD` (`be_aas.h:34`): string fields hold at most
/// this many bytes including the terminator.
const MAX_STRINGFIELD: usize = 80;
/// `MAX_CLIENTS` (`q_shared.h:1082`); weapon state handles run
/// 1..=MAX_CLIENTS.
const MAX_CLIENTS: usize = 64;

/// C `projectileinfo_t` (`be_ai_weap.h`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectileInfo {
    pub name: String,
    pub model: String,
    pub flags: i32,
    pub gravity: f32,
    pub damage: i32,
    pub radius: f32,
    pub visdamage: i32,
    pub damagetype: i32,
    pub healthinc: i32,
    pub push: f32,
    pub detonation: f32,
    pub bounce: f32,
    pub bouncefric: f32,
    pub bouncestop: f32,
}

/// C `weaponinfo_t` (`be_ai_weap.h`). `proj` is filled by fixup
/// from the named projectile (`be_ai_weap.c:304-318`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeaponInfo {
    pub valid: bool,
    pub number: i32,
    pub name: String,
    pub model: String,
    pub level: i32,
    pub weaponindex: i32,
    pub flags: i32,
    pub projectile: String,
    pub numprojectiles: i32,
    pub hspread: f32,
    pub vspread: f32,
    pub speed: f32,
    pub acceleration: f32,
    pub recoil: [f32; 3],
    pub offset: [f32; 3],
    pub angleoffset: [f32; 3],
    pub extrazvelocity: f32,
    pub ammoamount: i32,
    pub ammoindex: i32,
    pub activate: f32,
    pub reload: f32,
    pub spinup: f32,
    pub spindown: f32,
    pub proj: ProjectileInfo,
}

/// The parsed weapon config, C `weaponconfig_t`
/// (`be_ai_weap.c:113`). `weapons` has `max_weaponinfo` slots;
/// undefined ones have `valid == false`.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponConfig {
    pub weapons: Vec<WeaponInfo>,
    pub projectiles: Vec<ProjectileInfo>,
}

impl WeaponConfig {
    /// C `numweapons`: the slot count, not the defined count.
    pub fn num_weapons(&self) -> i32 {
        self.weapons.len() as i32
    }
}

/// `ReadNumber` (`l_struct.c:76`) for an `FT_INT` field: optional
/// `-` punctuation, integer token only (a float token is an error),
/// range [-32768, 32767] (`l_struct.c:142`).
fn read_int(reader: &mut Reader) -> Result<i32, ConfigError> {
    let (negative, token) = read_number_token(reader)?;
    if token.subtype & TT_FLOAT != 0 {
        return Err(reader.error("unexpected float".to_string()));
    }
    let value = if negative {
        -token.int_value
    } else {
        token.int_value
    };
    if !(-32768..=32767).contains(&value) {
        return Err(reader.error(format!("value {} out of range [-32768, 32767]", value)));
    }
    Ok(value)
}

/// `ReadNumber` for an `FT_FLOAT` field: integer tokens convert
/// (`l_struct.c:179-182`).
fn read_float(reader: &mut Reader) -> Result<f32, ConfigError> {
    let (negative, token) = read_number_token(reader)?;
    let value = if token.subtype & TT_FLOAT != 0 {
        token.float_value
    } else {
        token.int_value as f32
    };
    Ok(if negative { -value } else { value })
}

fn read_number_token(reader: &mut Reader) -> Result<(bool, script::Token), ConfigError> {
    let mut token = reader.expect_any()?;
    let mut negative = false;
    if token.ty == TokenType::Punctuation {
        if token.text != "-" {
            return Err(reader.error(format!("unexpected punctuation {}", token.text)));
        }
        negative = true;
        token = reader.expect_any()?;
    }
    if token.ty != TokenType::Number {
        return Err(reader.error(format!("expected number, found {}", token.text)));
    }
    Ok((negative, token))
}

/// `ReadString` (`l_struct.c:216`): a string token, truncated to
/// `MAX_STRINGFIELD - 1` characters by `Q_strncpyz`.
fn read_string(reader: &mut Reader) -> Result<String, ConfigError> {
    let token = reader.expect_type(TokenType::String, 0)?;
    Ok(token.text.chars().take(MAX_STRINGFIELD - 1).collect())
}

/// An `FT_FLOAT|FT_ARRAY` field of 3 (`l_struct.c:254-318`):
/// `{ f, f, f }`, commas required, early `}` leaves the rest zero.
fn read_float_array3(reader: &mut Reader) -> Result<[f32; 3], ConfigError> {
    reader.expect_str("{")?;
    let mut out = [0.0f32; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        if reader.check_str("}") {
            return Ok(out);
        }
        *slot = read_float(reader)?;
        if i < 2 {
            let token = reader.expect_any()?;
            if token.text == "}" {
                return Ok(out);
            }
            if token.text != "," {
                return Err(reader.error(format!("expected a comma, found {}", token.text)));
            }
        }
    }
    // After the third element C still expects `,` or `}`
    // (l_struct.c:308-317); a comma then demands the closing brace
    // check at the top of the next (nonexistent) iteration, so in
    // practice `}` must follow. Accept exactly `}` or `, }`.
    let token = reader.expect_any()?;
    if token.text == "," {
        reader.expect_str("}")?;
    } else if token.text != "}" {
        return Err(reader.error(format!("expected a comma, found {}", token.text)));
    }
    Ok(out)
}

/// `ReadStructure` (`l_struct.c:234`) for `weaponinfo_fields`
/// (`be_ai_weap.c:55-80`): `{ field value ... }`, unknown fields
/// are an error, repeated fields overwrite.
fn read_weapon_info(reader: &mut Reader) -> Result<WeaponInfo, ConfigError> {
    let mut info = WeaponInfo::default();
    reader.expect_str("{")?;
    loop {
        let token = reader.expect_any()?;
        if token.text == "}" {
            break;
        }
        match token.text.as_str() {
            "number" => info.number = read_int(reader)?,
            "name" => info.name = read_string(reader)?,
            "level" => info.level = read_int(reader)?,
            "model" => info.model = read_string(reader)?,
            "weaponindex" => info.weaponindex = read_int(reader)?,
            "flags" => info.flags = read_int(reader)?,
            "projectile" => info.projectile = read_string(reader)?,
            "numprojectiles" => info.numprojectiles = read_int(reader)?,
            "hspread" => info.hspread = read_float(reader)?,
            "vspread" => info.vspread = read_float(reader)?,
            "speed" => info.speed = read_float(reader)?,
            "acceleration" => info.acceleration = read_float(reader)?,
            "recoil" => info.recoil = read_float_array3(reader)?,
            "offset" => info.offset = read_float_array3(reader)?,
            "angleoffset" => info.angleoffset = read_float_array3(reader)?,
            "extrazvelocity" => info.extrazvelocity = read_float(reader)?,
            "ammoamount" => info.ammoamount = read_int(reader)?,
            "ammoindex" => info.ammoindex = read_int(reader)?,
            "activate" => info.activate = read_float(reader)?,
            "reload" => info.reload = read_float(reader)?,
            "spinup" => info.spinup = read_float(reader)?,
            "spindown" => info.spindown = read_float(reader)?,
            other => {
                return Err(reader.error(format!("unknown structure field {}", other)));
            }
        }
    }
    Ok(info)
}

/// `ReadStructure` for `projectileinfo_fields`
/// (`be_ai_weap.c:83-101`).
fn read_projectile_info(reader: &mut Reader) -> Result<ProjectileInfo, ConfigError> {
    let mut info = ProjectileInfo::default();
    reader.expect_str("{")?;
    loop {
        let token = reader.expect_any()?;
        if token.text == "}" {
            break;
        }
        match token.text.as_str() {
            "name" => info.name = read_string(reader)?,
            "model" => info.model = read_string(reader)?,
            "flags" => info.flags = read_int(reader)?,
            "gravity" => info.gravity = read_float(reader)?,
            "damage" => info.damage = read_int(reader)?,
            "radius" => info.radius = read_float(reader)?,
            "visdamage" => info.visdamage = read_int(reader)?,
            "damagetype" => info.damagetype = read_int(reader)?,
            "healthinc" => info.healthinc = read_int(reader)?,
            "push" => info.push = read_float(reader)?,
            "detonation" => info.detonation = read_float(reader)?,
            "bounce" => info.bounce = read_float(reader)?,
            "bouncefric" => info.bouncefric = read_float(reader)?,
            "bouncestop" => info.bouncestop = read_float(reader)?,
            other => {
                return Err(reader.error(format!("unknown structure field {}", other)));
            }
        }
    }
    Ok(info)
}

/// `LoadWeaponConfig` (`be_ai_weap.c:198`) without file/libvar
/// handling: parse `weaponinfo { ... }` and
/// `projectileinfo { ... }` definitions, place weapons by their
/// `number` into `max_weaponinfo` slots, then fix up each valid
/// weapon's projectile by name. A weapon with no name, no
/// projectile, or an undefined projectile fails the whole load
/// (`be_ai_weap.c:289-319`), as does a weapon number outside
/// [0, max_weaponinfo) or more than `max_projectileinfo`
/// projectiles.
pub fn parse_weapon_config(
    source: &mut Source,
    loader: &mut dyn FileLoader,
    max_weaponinfo: usize,
    max_projectileinfo: usize,
) -> Result<WeaponConfig, ConfigError> {
    let mut reader = Reader::new(source, loader);
    let mut config = WeaponConfig {
        weapons: vec![WeaponInfo::default(); max_weaponinfo],
        projectiles: Vec::new(),
    };
    while let Some(token) = reader.next() {
        if token.text == "weaponinfo" {
            let info = read_weapon_info(&mut reader)?;
            if info.number < 0 || info.number >= max_weaponinfo as i32 {
                return Err(
                    reader.error(format!("weapon info number {} out of range", info.number))
                );
            }
            let number = info.number as usize;
            config.weapons[number] = info;
            config.weapons[number].valid = true;
        } else if token.text == "projectileinfo" {
            if config.projectiles.len() >= max_projectileinfo {
                return Err(reader.error(format!(
                    "more than {} projectiles defined",
                    max_projectileinfo
                )));
            }
            config.projectiles.push(read_projectile_info(&mut reader)?);
        } else {
            return Err(reader.error(format!("unknown definition {}", token.text)));
        }
    }
    for i in 0..config.weapons.len() {
        if !config.weapons[i].valid {
            continue;
        }
        if config.weapons[i].name.is_empty() {
            return Err(reader.error(format!("weapon {} has no name", i)));
        }
        if config.weapons[i].projectile.is_empty() {
            return Err(reader.error(format!(
                "weapon {} has no projectile",
                config.weapons[i].name
            )));
        }
        match config
            .projectiles
            .iter()
            .find(|p| p.name == config.weapons[i].projectile)
        {
            Some(proj) => {
                let proj = proj.clone();
                config.weapons[i].proj = proj;
            }
            None => {
                return Err(reader.error(format!(
                    "weapon {} uses undefined projectile",
                    config.weapons[i].name
                )));
            }
        }
    }
    Ok(config)
}

/// `LoadWeaponConfig` with its libvar limits (`be_ai_weap.c:208-221`):
/// `max_weaponinfo` / `max_projectileinfo`, default 32 each, a
/// negative value resets the libvar to "32". A missing file is
/// `Ok(None)`.
pub fn load_weapon_config(
    loader: &mut dyn FileLoader,
    filename: &str,
    libvars: &mut LibVars,
) -> Result<Option<WeaponConfig>, ConfigError> {
    let mut max_weaponinfo = libvars.value("max_weaponinfo", "32") as i32;
    if max_weaponinfo < 0 {
        max_weaponinfo = 32;
        libvars.set("max_weaponinfo", "32");
    }
    let mut max_projectileinfo = libvars.value("max_projectileinfo", "32") as i32;
    if max_projectileinfo < 0 {
        max_projectileinfo = 32;
        libvars.set("max_projectileinfo", "32");
    }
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
    parse_weapon_config(
        &mut source,
        loader,
        max_weaponinfo as usize,
        max_projectileinfo as usize,
    )
    .map(Some)
}

/// `WeaponWeightIndex` (`be_ai_weap.c:330`): for each weapon slot,
/// the index of its name in the weight config, or -1.
pub fn weapon_weight_index(weights: &WeightConfig, config: &WeaponConfig) -> Vec<i32> {
    config
        .weapons
        .iter()
        .map(|w| weights.find(&w.name))
        .collect()
}

/// One bot's weapon state, C `bot_weaponstate_t`
/// (`be_ai_weap.c:122`): a slot in the shared weight cache plus the
/// per-weapon weight indices.
#[derive(Clone, Debug, Default)]
struct WeaponState {
    weight_slot: Option<usize>,
    weight_index: Vec<i32>,
}

/// The weapon AI globals (`be_ai_weap.c:128-129`) as an owned
/// value: the weapon config, per-bot states addressed by handle
/// 1..=MAX_CLIENTS, and the shared weight file cache the states
/// reference (two bots loading the same weights file share one
/// config, as in C).
pub struct WeaponAi {
    config: Option<WeaponConfig>,
    states: Vec<Option<WeaponState>>,
    weights: WeightCache,
}

impl Default for WeaponAi {
    fn default() -> Self {
        Self::new()
    }
}

impl WeaponAi {
    pub fn new() -> WeaponAi {
        WeaponAi {
            config: None,
            states: vec![None; MAX_CLIENTS + 1],
            weights: WeightCache::new(),
        }
    }

    pub fn config(&self) -> Option<&WeaponConfig> {
        self.config.as_ref()
    }

    /// `BotSetupWeaponAI` (`be_ai_weap.c:492`): load the file named
    /// by the `weaponconfig` libvar (default "weapons.c").
    pub fn setup(&mut self, loader: &mut dyn FileLoader, libvars: &mut LibVars) -> i32 {
        let file = libvars.string("weaponconfig", "weapons.c").to_string();
        match load_weapon_config(loader, &file, libvars) {
            Ok(Some(config)) => {
                self.config = Some(config);
                BLERR_NOERROR
            }
            _ => {
                self.config = None;
                BLERR_CANNOTLOADWEAPONCONFIG
            }
        }
    }

    /// `BotShutdownWeaponAI` (`be_ai_weap.c:516`).
    pub fn shutdown(&mut self) {
        self.config = None;
        self.states.fill(None);
        self.weights.shutdown();
    }

    /// `BotAllocWeaponState` (`be_ai_weap.c:450`): first free
    /// handle, 0 when full.
    pub fn alloc_state(&mut self) -> i32 {
        for (handle, slot) in self.states.iter_mut().enumerate().skip(1) {
            if slot.is_none() {
                *slot = Some(WeaponState::default());
                return handle as i32;
            }
        }
        0
    }

    /// `BotFreeWeaponState` (`be_ai_weap.c:470`).
    pub fn free_state(&mut self, handle: i32) {
        if handle > 0 && handle <= MAX_CLIENTS as i32 {
            self.states[handle as usize] = None;
        }
    }

    /// `BotResetWeaponState` (`be_ai_weap.c:441`): empty in C.
    pub fn reset_state(&mut self, _handle: i32) {}

    fn state(&self, handle: i32) -> Option<&WeaponState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.states[handle as usize].as_ref()
    }

    /// `BotLoadWeaponWeights` (`be_ai_weap.c:364`): replace the
    /// state's weight config with the named file (through the
    /// shared cache; `reload` is the `bot_reloadcharacters`
    /// libvar) and rebuild the weapon weight index. Loading
    /// weights before setup loads them, then fails with
    /// [`BLERR_CANNOTLOADWEAPONCONFIG`] (`be_ai_weap.c:378`).
    pub fn load_weapon_weights(
        &mut self,
        handle: i32,
        loader: &mut dyn FileLoader,
        filename: &str,
        reload: bool,
    ) -> i32 {
        if self.state(handle).is_none() {
            return BLERR_CANNOTLOADWEAPONWEIGHTS;
        }
        {
            let state = self.states[handle as usize].as_mut().unwrap();
            state.weight_slot = None;
            state.weight_index = Vec::new();
        }
        let Some(slot) = self.weights.load(loader, filename, reload) else {
            return BLERR_CANNOTLOADWEAPONWEIGHTS;
        };
        self.states[handle as usize].as_mut().unwrap().weight_slot = Some(slot);
        let Some(config) = &self.config else {
            return BLERR_CANNOTLOADWEAPONCONFIG;
        };
        let index = weapon_weight_index(self.weights.get(slot).unwrap(), config);
        self.states[handle as usize].as_mut().unwrap().weight_index = index;
        BLERR_NOERROR
    }

    /// The state's weight config, for `ScaleWeight`-style mutation
    /// shared with every bot using the same file.
    pub fn weapon_weights_mut(&mut self, handle: i32) -> Option<&mut WeightConfig> {
        let slot = self.state(handle)?.weight_slot?;
        self.weights.get_mut(slot)
    }

    /// `BotGetWeaponInfo` (`be_ai_weap.c:388`). Weapon numbers are
    /// valid in 1..=numweapons per `BotValidWeaponNumber`
    /// (`be_ai_weap.c:139`); `weapon == numweapons` passes that
    /// test and reads out of bounds in C, returning `None` here.
    /// Note weapon 0 is rejected even though slot 0 can hold a
    /// valid weapon.
    pub fn weapon_info(&self, handle: i32, weapon: i32) -> Option<&WeaponInfo> {
        let config = self.config.as_ref()?;
        if weapon <= 0 || weapon > config.num_weapons() {
            return None;
        }
        self.state(handle)?;
        config.weapons.get(weapon as usize)
    }

    /// `BotChooseBestFightWeapon` (`be_ai_weap.c:404`): the valid
    /// weapon with a named weight whose fuzzy weight for this
    /// inventory is largest and > 0; ties go to the lower number;
    /// 0 when nothing qualifies, the state is invalid, setup has
    /// not run, or no weights are loaded.
    pub fn choose_best_fight_weapon(&self, handle: i32, inventory: &[i32]) -> i32 {
        let Some(state) = self.state(handle) else {
            return 0;
        };
        let Some(config) = &self.config else {
            return 0;
        };
        let Some(weights) = state.weight_slot.and_then(|slot| self.weights.get(slot)) else {
            return 0;
        };
        let mut best_weight = 0.0f32;
        let mut best_weapon = 0;
        for (i, weapon) in config.weapons.iter().enumerate() {
            if !weapon.valid {
                continue;
            }
            let Some(&index) = state.weight_index.get(i) else {
                continue;
            };
            if index < 0 {
                continue;
            }
            let weight = weights.fuzzy_weight(inventory, index);
            if weight > best_weight {
                best_weight = weight;
                best_weapon = i as i32;
            }
        }
        best_weapon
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

    // Inventory: 1 = gauntlet owned, 5 = rocket launcher owned,
    // 10 = rockets, 7 = shotgun owned, 12 = shells.
    const WEAPONS: &str = "\
projectileinfo
{
    name \"rocket\"
    model \"models/ammo/rocket.md3\"
    gravity 0
    damage 100
    radius 120
    damagetype 3
    push 200
}
projectileinfo
{
    name \"shell\"
    damage 10
    damagetype 1
}
weaponinfo
{
    number 5
    name \"Rocket Launcher\"
    model \"models/weapons2/rocketl/rocketl.md3\"
    level 3
    weaponindex 5
    projectile \"rocket\"
    numprojectiles 1
    hspread 0
    speed 900
    recoil { 0, 0, 0 }
    offset { 8, 0, -4 }
    ammoamount 1
    ammoindex 10
    activate 0.5
    reload 0.8
}
weaponinfo
{
    number 3
    name \"Shotgun\"
    level 1
    weaponindex 3
    projectile \"shell\"
    numprojectiles 11
    hspread 700
    ammoamount 1
    ammoindex 12
    reload 1
}
weaponinfo
{
    number 1
    name \"Gauntlet\"
    level 0
    weaponindex 1
    projectile \"shell\"
    ammoamount 0
    ammoindex 0
}
";

    const WEAPON_WEIGHTS: &str = "\
weight \"Gauntlet\"
{
    switch(1)
    {
        case 0: return 0;
        default: return 10;
    }
}
weight \"Shotgun\"
{
    switch(7)
    {
        case 0: return 0;
        default:
        {
            switch(12)
            {
                case 0: return 0;
                case 10: return 40;
                default: return 60;
            }
        }
    }
}
weight \"Rocket Launcher\"
{
    switch(5)
    {
        case 0: return 0;
        default:
        {
            switch(10)
            {
                case 0: return 0;
                case 5: return 80;
                default: return 100;
            }
        }
    }
}
";

    fn inventory(pairs: &[(usize, i32)]) -> Vec<i32> {
        let mut inv = vec![0; 64];
        for &(i, v) in pairs {
            inv[i] = v;
        }
        inv
    }

    #[test]
    fn parse_weapon_config_slots_and_fixup() {
        let mut l = loader(&[("weapons.c", WEAPONS)]);
        let mut libvars = LibVars::new();
        let config = load_weapon_config(&mut l, "weapons.c", &mut libvars)
            .unwrap()
            .unwrap();
        // numweapons is the max_weaponinfo slot count (default 32),
        // not the 3 defined (be_ai_weap.c:208, 237).
        assert_eq!(config.num_weapons(), 32);
        assert_eq!(config.projectiles.len(), 2);
        let rl = &config.weapons[5];
        assert!(rl.valid);
        assert_eq!(rl.name, "Rocket Launcher");
        assert_eq!(rl.weaponindex, 5);
        assert_eq!(rl.ammoindex, 10);
        assert_eq!(rl.speed, 900.0);
        assert_eq!(rl.offset, [8.0, 0.0, -4.0]);
        assert_eq!(rl.activate, 0.5);
        // Integer token into a float field converts (l_struct.c:181):
        // reload 1 -> 1.0 on the shotgun.
        assert_eq!(config.weapons[3].reload, 1.0);
        assert_eq!(config.weapons[3].hspread, 700.0);
        // Projectile fixup copies by name (be_ai_weap.c:305-312).
        assert_eq!(rl.proj.name, "rocket");
        assert_eq!(rl.proj.damage, 100);
        assert_eq!(rl.proj.radius, 120.0);
        assert_eq!(rl.proj.damagetype, DAMAGETYPE_IMPACT | DAMAGETYPE_RADIAL);
        assert_eq!(config.weapons[3].proj.damage, 10);
        // Undefined slots are invalid and zeroed.
        assert!(!config.weapons[0].valid);
        assert!(!config.weapons[2].valid);
        // Libvar defaults materialized.
        assert_eq!(libvars.get_value("max_weaponinfo"), 32.0);
    }

    #[test]
    fn parse_weapon_config_errors() {
        let mut libvars = LibVars::new();
        // Undefined projectile fails the load (be_ai_weap.c:313-318).
        let mut l = loader(&[(
            "weapons.c",
            "weaponinfo { number 1 name \"X\" projectile \"nope\" }",
        )]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // No name (be_ai_weap.c:292-297).
        let mut l = loader(&[(
            "weapons.c",
            "projectileinfo { name \"p\" } weaponinfo { number 1 projectile \"p\" }",
        )]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Weapon number at/over the slot count (be_ai_weap.c:251).
        let mut l = loader(&[(
            "weapons.c",
            "projectileinfo { name \"p\" } weaponinfo { number 32 name \"X\" projectile \"p\" }",
        )]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Unknown field (l_struct.c:249-253).
        let mut l = loader(&[("weapons.c", "weaponinfo { number 1 bogus 2 }")]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Unknown definition (be_ai_weap.c:279-285).
        let mut l = loader(&[("weapons.c", "iteminfo { }")]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Float token into an int field (l_struct.c:110-116).
        let mut l = loader(&[("weapons.c", "weaponinfo { number 1.5 }")]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Int field range is a short's (l_struct.c:142).
        let mut l = loader(&[("weapons.c", "weaponinfo { number 1 level 40000 }")]);
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
        // Missing file: Ok(None).
        let mut l = loader(&[]);
        assert!(
            load_weapon_config(&mut l, "weapons.c", &mut libvars)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn negative_libvar_limit_resets_to_32() {
        // be_ai_weap.c:209-221. Note LibVarStringValue cannot parse
        // "-1" (it yields 0), so a negative limit only arrives if
        // the value was set some other way; emulate by checking the
        // zero case: max 0 slots, any weapon number out of range.
        let mut l = loader(&[("weapons.c", WEAPONS)]);
        let mut libvars = LibVars::new();
        libvars.set("max_weaponinfo", "0");
        assert!(load_weapon_config(&mut l, "weapons.c", &mut libvars).is_err());
    }

    #[test]
    fn choose_best_fight_weapon_by_inventory_and_ammo() {
        // be_ai_weap.c:404-434 with the weight file above: ammo
        // counts enter through switch(10)/switch(12).
        let mut l = loader(&[("weapons.c", WEAPONS), ("bots/w_w.c", WEAPON_WEIGHTS)]);
        let mut libvars = LibVars::new();
        let mut ai = WeaponAi::new();
        assert_eq!(ai.setup(&mut l, &mut libvars), BLERR_NOERROR);
        let handle = ai.alloc_state();
        assert_eq!(handle, 1);
        // No weights loaded yet: 0 (be_ai_weap.c:417).
        assert_eq!(
            ai.choose_best_fight_weapon(handle, &inventory(&[(5, 1)])),
            0
        );
        assert_eq!(
            ai.load_weapon_weights(handle, &mut l, "bots/w_w.c", false),
            BLERR_NOERROR
        );

        // Nothing owned: the gauntlet weight still yields 10,
        // because inventory 0 equals its case 0 and the next case
        // is the default, which wins outright
        // (be_ai_weight.c:602-603). Shotgun/RL ammo switches yield
        // 0 at 0 ammo (interpolation scale 0 into case 10/5).
        assert_eq!(ai.choose_best_fight_weapon(handle, &inventory(&[])), 1);
        // Gauntlet only: 10.
        assert_eq!(
            ai.choose_best_fight_weapon(handle, &inventory(&[(1, 1)])),
            1
        );
        // Rocket launcher with no rockets weighs 0; gauntlet wins.
        assert_eq!(
            ai.choose_best_fight_weapon(handle, &inventory(&[(1, 1), (5, 1), (10, 0)])),
            1
        );
        // 5 rockets: RL weight is the default 100, not case 5's 80
        // (inventory equals case 5, next case is default;
        // be_ai_weight.c:602-603). Shells interpolate: 5 -> 20.
        // RL wins.
        assert_eq!(
            ai.choose_best_fight_weapon(
                handle,
                &inventory(&[(1, 1), (3, 1), (7, 1), (12, 5), (5, 1), (10, 5)])
            ),
            5
        );
        // 2 rockets interpolate RL to 32; shotgun with 20 shells is
        // 60. Shotgun wins.
        assert_eq!(
            ai.choose_best_fight_weapon(handle, &inventory(&[(7, 1), (12, 20), (5, 1), (10, 2)])),
            3
        );
        // Invalid handle: 0.
        assert_eq!(ai.choose_best_fight_weapon(0, &inventory(&[(1, 1)])), 0);
        assert_eq!(ai.choose_best_fight_weapon(99, &inventory(&[(1, 1)])), 0);
    }

    #[test]
    fn weapon_info_bounds() {
        let mut l = loader(&[("weapons.c", WEAPONS)]);
        let mut libvars = LibVars::new();
        let mut ai = WeaponAi::new();
        assert_eq!(ai.setup(&mut l, &mut libvars), BLERR_NOERROR);
        let handle = ai.alloc_state();
        assert_eq!(ai.weapon_info(handle, 5).unwrap().name, "Rocket Launcher");
        // Weapon 0 rejected (be_ai_weap.c:139: weaponnum <= 0).
        assert!(ai.weapon_info(handle, 0).is_none());
        // numweapons itself passes the C test and reads OOB; None.
        assert!(ai.weapon_info(handle, 32).is_none());
        assert!(ai.weapon_info(handle, 33).is_none());
        // Invalid handle: None (be_ai_weap.c:393-394).
        assert!(ai.weapon_info(0, 5).is_none());
    }

    #[test]
    fn setup_and_weights_failure_codes() {
        let mut l = loader(&[("bots/w_w.c", WEAPON_WEIGHTS)]);
        let mut libvars = LibVars::new();
        let mut ai = WeaponAi::new();
        // weapons.c missing: BLERR_CANNOTLOADWEAPONCONFIG
        // (be_ai_weap.c:498-502).
        assert_eq!(ai.setup(&mut l, &mut libvars), BLERR_CANNOTLOADWEAPONCONFIG);
        let handle = ai.alloc_state();
        // Weights load, then config check fails: 12
        // (be_ai_weap.c:372-378).
        assert_eq!(
            ai.load_weapon_weights(handle, &mut l, "bots/w_w.c", false),
            BLERR_CANNOTLOADWEAPONCONFIG
        );
        // Missing weights file: 11 (be_ai_weap.c:373-377).
        assert_eq!(
            ai.load_weapon_weights(handle, &mut l, "bots/missing_w.c", false),
            BLERR_CANNOTLOADWEAPONWEIGHTS
        );
        // Invalid handle: 11 (be_ai_weap.c:368-369).
        assert_eq!(
            ai.load_weapon_weights(0, &mut l, "bots/w_w.c", false),
            BLERR_CANNOTLOADWEAPONWEIGHTS
        );
        // Choose before setup: 0.
        assert_eq!(
            ai.choose_best_fight_weapon(handle, &inventory(&[(1, 1)])),
            0
        );
        ai.free_state(handle);
        assert_eq!(ai.alloc_state(), handle);
        ai.shutdown();
        assert!(ai.config().is_none());
    }

    #[test]
    fn weapon_weight_index_by_name() {
        // be_ai_weap.c:330-342: every slot, invalid ones included,
        // gets FindFuzzyWeight(name); unnamed slots get -1.
        let mut l = loader(&[("weapons.c", WEAPONS), ("bots/w_w.c", WEAPON_WEIGHTS)]);
        let mut libvars = LibVars::new();
        let config = load_weapon_config(&mut l, "weapons.c", &mut libvars)
            .unwrap()
            .unwrap();
        let weights = crate::weight::load_weight_config(&mut l, "bots/w_w.c")
            .unwrap()
            .unwrap();
        let index = weapon_weight_index(&weights, &config);
        assert_eq!(index.len(), 32);
        assert_eq!(index[1], 0); // Gauntlet
        assert_eq!(index[3], 1); // Shotgun
        assert_eq!(index[5], 2); // Rocket Launcher
        assert_eq!(index[0], -1);
        assert_eq!(index[2], -1);
    }
}
