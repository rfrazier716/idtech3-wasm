//! Goal AI (`be_ai_goal.c`): item config, level items, per-bot goal
//! stack + avoid list, and fuzzy long-term / nearby item choice.
//! Also the route-prediction helpers the goal layer's consumers use
//! (`AAS_PredictRoute`, `AAS_NearestHideArea`, `AAS_RandomGoalArea`
//! from `be_aas_route.c`, left to M3 by `route.rs`).
//!
//! Choice behavior, exactly as C: every level item that passes the
//! gametype / notbot / goal-area / spawned-entity filters and has a
//! named fuzzy weight is scored `fuzzy_weight(inventory)`, plus the
//! `droppedweight` libvar (default 1000) for dropped items, times
//! the roam weight for `item_botroam`; a positive score is divided
//! by `traveltime * 0.01` (travel time in centiseconds) and the
//! strictly greatest wins, so ties go to the item earlier in the
//! level-item list. That list is prepend-ordered: the last entity
//! scanned at init (and the most recently dropped item) is scanned
//! first. An item whose avoid time still exceeds the trip
//! (`avoidtime - t * 0.009 > 0`) is skipped. The winner is pushed
//! on the goal stack and added to the avoid list for its respawn
//! time (clamped to at least 10s, default 30s, dropped items 10s).
//! Nearby choice additionally requires `t < maxtime` and, for
//! non-dropped items when a long-term goal is given, a back-trip
//! to the long-term goal no longer than the direct trip; that
//! back-trip is only tested for a candidate already beating the
//! incumbent, so a rejected candidate does not raise the bar.
//!
//! World queries C makes through globals (`AAS_Time`,
//! `BotReachabilityArea`, `AAS_AreaTravelTimeToGoalArea`, BSP
//! entity epairs, live entities, BSP traces) are the [`GoalWorld`]
//! trait plus plain data slices, implemented by the facade;
//! [`AasGoalWorld`] covers the AAS/router half. Quirks preserved
//! are flagged `QUIRK:` inline. Notable ones: the goal stack holds
//! 7 goals, not 8 (`MAX_GOALSTACK - 1`); avoid slot 0 initially
//! "matches" goal number 0; at time 0 no avoid slot is expired, so
//! the first avoid add is dropped; dropped items are numbered
//! `numlevelitems + entitynum` without incrementing the count;
//! `BotItemGoalInVisButNotVisible` tests `origin + mins`, not the
//! box middle; `AAS_AreaVisible` is a stub returning false, which
//! makes hide-area search return the first area entered that is
//! not the enemy's and not within 40 units of the enemy (subject
//! to the travel-time pruning in the C loop, kept faithfully).

extern crate alloc;

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use script::{FileLoader, GlobalDefines, Source, TokenType};

use crate::Vec3;
use crate::aas::{
    AREA_GROUNDED, AREACONTENTS_JUMPPAD, Aas, FACE_GROUND, PRESENCE_CROUCH, PRESENCE_NORMAL,
    TRAVEL_BARRIERJUMP, TRAVEL_GRAPPLEHOOK, TRAVEL_WALKOFFLEDGE, TRAVEL_WATERJUMP, TRAVELTYPE_MASK,
    length, sub,
};
use crate::character::MAX_CLIENTS;
use crate::config::{ConfigError, LibVars, Reader, TT_FLOAT};
use crate::movement::{BspTrace, CONTENTS_SOLID, CONTENTS_WATER, presence_type_bounding_box};
use crate::route::{
    Router, area_contents_travel_flags, area_swim, area_travel_time, travel_flag_for_type,
};
use crate::weight::{WeightCache, WeightConfig};

/// `MAX_AVOIDGOALS` (`be_ai_goal.h`).
pub const MAX_AVOIDGOALS: usize = 256;
/// `MAX_GOALSTACK` (`be_ai_goal.h`); only `MAX_GOALSTACK - 1`
/// goals fit (push rejects at `top >= MAX_GOALSTACK - 1`).
pub const MAX_GOALSTACK: usize = 8;

pub const GFL_NONE: i32 = 0;
pub const GFL_ITEM: i32 = 1;
pub const GFL_ROAM: i32 = 2;
pub const GFL_DROPPED: i32 = 4;

/// Item flags (`be_ai_goal.c:58-62`).
pub const IFL_NOTFREE: i32 = 1;
pub const IFL_NOTTEAM: i32 = 2;
pub const IFL_NOTSINGLE: i32 = 4;
pub const IFL_NOTBOT: i32 = 8;
pub const IFL_ROAM: i32 = 16;

/// Gametypes (`be_ai_goal.c:85-100`, without MISSIONPACK): team
/// games are `>= GT_TEAM`.
pub const GT_FFA: i32 = 0;
pub const GT_TOURNAMENT: i32 = 1;
pub const GT_SINGLE_PLAYER: i32 = 2;
pub const GT_TEAM: i32 = 3;
pub const GT_CTF: i32 = 4;

/// `BLERR_CANNOTLOADITEMWEIGHTS` (`botlib.h:76`).
pub const BLERR_CANNOTLOADITEMWEIGHTS: i32 = 9;
/// `BLERR_CANNOTLOADITEMCONFIG` (`botlib.h:77`).
pub const BLERR_CANNOTLOADITEMCONFIG: i32 = 10;
/// `BLERR_NOERROR` (`botlib.h:67`).
pub const BLERR_NOERROR: i32 = 0;

/// `ET_ITEM` (`bg_public.h`, noted at `be_ai_goal.c:1029`).
pub const ET_ITEM: i32 = 2;
/// `CONTENTS_PLAYERCLIP` (`surfaceflags.h:42`).
pub const CONTENTS_PLAYERCLIP: i32 = 0x1_0000;

const AVOID_MINIMUM_TIME: f32 = 10.0;
const AVOID_DEFAULT_TIME: f32 = 30.0;
const AVOID_DROPPED_TIME: f32 = 10.0;
const TRAVELTIME_SCALE: f32 = 0.01;
/// `MAX_STRINGFIELD` (`be_aas.h:34`).
const MAX_STRINGFIELD: usize = 80;
/// Classname field width (`be_ai_goal.c:127`).
const MAX_CLASSNAME: usize = 32;

/// One bot goal, C `bot_goal_t` (`be_ai_goal.h`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Goal {
    pub origin: Vec3,
    pub areanum: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub entitynum: i32,
    pub number: i32,
    pub flags: i32,
    pub iteminfo: i32,
}

/// One item definition, C `iteminfo_t` (`be_ai_goal.c:122`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemInfo {
    pub classname: String,
    pub name: String,
    pub model: String,
    pub modelindex: i32,
    pub ty: i32,
    pub index: i32,
    pub respawntime: f32,
    pub mins: Vec3,
    pub maxs: Vec3,
    /// Position in the config, assigned at parse (`be_ai_goal.c:311`).
    pub number: i32,
}

/// The parsed item config, C `itemconfig_t`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ItemConfig {
    pub items: Vec<ItemInfo>,
}

/// One item instance in the level, C `levelitem_t`
/// (`be_ai_goal.c:106`). `timeout == 0` is a stationary item;
/// nonzero is a dropped item expiring at that time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LevelItem {
    pub number: i32,
    pub iteminfo: i32,
    pub flags: i32,
    /// Fixed roam weight (`item_botroam` only).
    pub weight: f32,
    pub origin: Vec3,
    pub goalareanum: i32,
    pub goalorigin: Vec3,
    pub entitynum: i32,
    pub timeout: f32,
}

/// `target_location` (`be_ai_goal.c:65`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapLocation {
    pub origin: Vec3,
    pub areanum: i32,
    pub name: String,
}

/// `info_camp` (`be_ai_goal.c:74`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CampSpot {
    pub origin: Vec3,
    pub areanum: i32,
    pub name: String,
    pub range: f32,
    pub weight: f32,
    pub wait: f32,
    pub random: f32,
}

/// One BSP entity's epairs, as `AAS_NextBSPEntity` +
/// `AAS_ValueForBSPEpairKey` present them. Keys match
/// case-insensitively (`Q_stricmp` in the C epair lookup).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BspEntity {
    pub pairs: Vec<(String, String)>,
}

impl BspEntity {
    pub fn value(&self, key: &str) -> Option<&str> {
        self.pairs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }

    /// `AAS_IntForBSPEpairKey`: `atoi`, and an absent key leaves
    /// the caller's variable untouched (hence `Option`).
    pub fn int(&self, key: &str) -> Option<i32> {
        self.value(key).map(atoi)
    }

    /// `AAS_FloatForBSPEpairKey`: `atof`, absent leaves untouched.
    pub fn float(&self, key: &str) -> Option<f32> {
        self.value(key).map(atof)
    }

    /// `AAS_VectorForBSPEpairKey`: `sscanf("%f %f %f")`; false
    /// when the key is absent. A short vector leaves the rest 0
    /// here (C leaves them as the caller had them; every goal
    /// caller passes a fresh or reused buffer it then reads whole).
    pub fn vector(&self, key: &str) -> Option<Vec3> {
        let text = self.value(key)?;
        let mut out = [0.0f32; 3];
        for (slot, word) in out.iter_mut().zip(text.split_whitespace()) {
            *slot = atof(word);
        }
        Some(out)
    }
}

/// C `atoi`: leading whitespace, sign, digits; 0 if none.
fn atoi(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    let mut sign = 1i32;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        if bytes[i] == b'-' {
            sign = -1;
        }
        i += 1;
    }
    let mut value = 0i32;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        value = value
            .wrapping_mul(10)
            .wrapping_add((bytes[i] - b'0') as i32);
        i += 1;
    }
    sign.wrapping_mul(value)
}

/// C `atof` for the plain decimals epairs carry.
fn atof(text: &str) -> f32 {
    let text = text.trim_start();
    let mut end = 0;
    for (i, c) in text.char_indices() {
        if c.is_ascii_digit() || matches!(c, '-' | '+' | '.' | 'e' | 'E') {
            end = i + c.len_utf8();
        } else {
            break;
        }
    }
    text[..end].parse::<f32>().unwrap_or(0.0)
}

/// The live-entity fields goal code reads (`aas_entityinfo_t`
/// subset + `AAS_EntityType` / `AAS_EntityModelindex`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntitySnapshot {
    pub num: i32,
    pub ty: i32,
    pub modelindex: i32,
    pub origin: Vec3,
    pub lastvisorigin: Vec3,
    pub ltime: f32,
}

/// World queries the goal layer makes through C globals. The
/// facade implements this over the loaded AAS, router, BSP and
/// entity state; [`AasGoalWorld`] is the AAS/router half.
pub trait GoalWorld {
    /// `AAS_Time()`: level time in seconds.
    fn time(&self) -> f32;
    /// `BotReachabilityArea(origin, client)` (`be_ai_move.c:299`):
    /// the reachability area the bot is in, 0 if none.
    fn reachability_area(&mut self, origin: Vec3, client: i32) -> i32;
    /// `AAS_AreaReachability(areanum)`: area has reachabilities.
    fn area_reachability(&self, areanum: i32) -> bool;
    /// `AAS_AreaTravelTimeToGoalArea`, centiseconds, 0 unreachable.
    fn travel_time(
        &mut self,
        areanum: i32,
        origin: Vec3,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32;
    /// `AAS_PointAreaNum`.
    fn point_area_num(&self, point: Vec3) -> i32;
    /// `AAS_PointContents` (`CONTENTS_*` bits).
    fn point_contents(&self, point: Vec3) -> i32;
    /// `AAS_Trace(start, mins, maxs, end, passent, contents)`;
    /// `None` box is C's `NULL` point trace.
    fn trace_bsp(
        &self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        passent: i32,
        contents: i32,
    ) -> BspTrace;
    /// `AAS_DropToFloor`: dropped origin, `None` if start solid.
    fn drop_to_floor(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> Option<Vec3>;
    /// `AAS_BestReachableArea`: (goal area, goal origin).
    fn best_reachable_area(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> (i32, Vec3);
    /// `AAS_BestReachableFromJumpPadArea`. Needs BSP brush models
    /// and client-movement hit tests the M2 layer does not expose;
    /// the default is C's not-found result.
    fn best_reachable_from_jumppad_area(&self, _origin: Vec3, _mins: Vec3, _maxs: Vec3) -> i32 {
        0
    }
    /// `AAS_AreaJumpPad(areanum)`.
    fn area_jumppad(&self, areanum: i32) -> bool;
    /// `AAS_Loaded()`.
    fn aas_loaded(&self) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------
// Item config parsing (LoadItemConfig)
// ---------------------------------------------------------------------------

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

/// `ReadNumber` FT_INT (`l_struct.c:76`): integer token only,
/// range [-32768, 32767].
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

/// `ReadNumber` FT_FLOAT: integer tokens convert.
fn read_float(reader: &mut Reader) -> Result<f32, ConfigError> {
    let (negative, token) = read_number_token(reader)?;
    let value = if token.subtype & TT_FLOAT != 0 {
        token.float_value
    } else {
        token.int_value as f32
    };
    Ok(if negative { -value } else { value })
}

/// `ReadString` FT_STRING: truncated to `MAX_STRINGFIELD - 1`.
fn read_string(reader: &mut Reader) -> Result<String, ConfigError> {
    let token = reader.expect_type(TokenType::String, 0)?;
    Ok(token.text.chars().take(MAX_STRINGFIELD - 1).collect())
}

/// FT_FLOAT|FT_ARRAY of 3: `{ f, f, f }`, early `}` leaves zeros.
fn read_float_array3(reader: &mut Reader) -> Result<Vec3, ConfigError> {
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
    let token = reader.expect_any()?;
    if token.text == "," {
        reader.expect_str("}")?;
    } else if token.text != "}" {
        return Err(reader.error(format!("expected a comma, found {}", token.text)));
    }
    Ok(out)
}

/// `ReadStructure` for `iteminfo_fields` (`be_ai_goal.c:141`).
fn read_item_info(reader: &mut Reader, classname: String) -> Result<ItemInfo, ConfigError> {
    let mut info = ItemInfo {
        classname,
        ..ItemInfo::default()
    };
    reader.expect_str("{")?;
    loop {
        let token = reader.expect_any()?;
        if token.text == "}" {
            break;
        }
        match token.text.as_str() {
            "name" => info.name = read_string(reader)?,
            "model" => info.model = read_string(reader)?,
            "modelindex" => info.modelindex = read_int(reader)?,
            "type" => info.ty = read_int(reader)?,
            "index" => info.index = read_int(reader)?,
            "respawntime" => info.respawntime = read_float(reader)?,
            "mins" => info.mins = read_float_array3(reader)?,
            "maxs" => info.maxs = read_float_array3(reader)?,
            other => {
                return Err(reader.error(format!("unknown structure field {}", other)));
            }
        }
    }
    Ok(info)
}

/// `LoadItemConfig` (`be_ai_goal.c:260`) without file handling:
/// `iteminfo "classname" { ... }` definitions, at most
/// `max_iteminfo` of them. The classname is truncated to 31
/// chars. An unknown definition or an overflow fails the load.
pub fn parse_item_config(
    source: &mut Source,
    loader: &mut dyn FileLoader,
    max_iteminfo: usize,
) -> Result<ItemConfig, ConfigError> {
    let mut reader = Reader::new(source, loader);
    let mut config = ItemConfig::default();
    while let Some(token) = reader.next() {
        if token.text != "iteminfo" {
            return Err(reader.error(format!("unknown definition {}", token.text)));
        }
        if config.items.len() >= max_iteminfo {
            return Err(reader.error(format!("more than {} item info defined", max_iteminfo)));
        }
        let classname = reader.expect_type(TokenType::String, 0)?.text;
        let classname: String = classname.chars().take(MAX_CLASSNAME - 1).collect();
        let mut info = read_item_info(&mut reader, classname)?;
        info.number = config.items.len() as i32;
        config.items.push(info);
    }
    Ok(config)
}

/// `LoadItemConfig` with its `max_iteminfo` libvar (default 256,
/// negative resets to 256). A missing file is `Ok(None)`.
pub fn load_item_config(
    loader: &mut dyn FileLoader,
    filename: &str,
    libvars: &mut LibVars,
) -> Result<Option<ItemConfig>, ConfigError> {
    let mut max_iteminfo = libvars.value("max_iteminfo", "256") as i32;
    if max_iteminfo < 0 {
        max_iteminfo = 256;
        libvars.set("max_iteminfo", "256");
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
    parse_item_config(&mut source, loader, max_iteminfo as usize).map(Some)
}

/// `ItemWeightIndex` (`be_ai_goal.c:328`): for each item info, the
/// index of its classname in the weight config, or -1.
pub fn item_weight_index(weights: &WeightConfig, config: &ItemConfig) -> Vec<i32> {
    config
        .items
        .iter()
        .map(|item| weights.find(&item.classname))
        .collect()
}

// ---------------------------------------------------------------------------
// Goal AI state (the be_ai_goal.c globals as an owned value)
// ---------------------------------------------------------------------------

/// One bot's goal state, C `bot_goalstate_t` (`be_ai_goal.c:165`).
#[derive(Clone, Debug)]
struct GoalState {
    client: i32,
    lastreachabilityarea: i32,
    /// Stack slots; `goalstacktop` is the C index, slot 0 unused.
    goalstack: [Goal; MAX_GOALSTACK],
    goalstacktop: usize,
    avoidgoals: [i32; MAX_AVOIDGOALS],
    avoidgoaltimes: [f32; MAX_AVOIDGOALS],
    weight_slot: Option<usize>,
    weight_index: Vec<i32>,
}

impl GoalState {
    fn new(client: i32) -> GoalState {
        GoalState {
            client,
            lastreachabilityarea: 0,
            goalstack: [Goal::default(); MAX_GOALSTACK],
            goalstacktop: 0,
            avoidgoals: [0; MAX_AVOIDGOALS],
            avoidgoaltimes: [0.0; MAX_AVOIDGOALS],
            weight_slot: None,
            weight_index: Vec::new(),
        }
    }
}

/// The goal AI globals (`be_ai_goal.c:185-199`) as an owned value:
/// item config, level items (list order = scan order, most recent
/// first), map locations, camp spots, per-bot states addressed by
/// handle 1..=MAX_CLIENTS, and the shared weight file cache.
pub struct GoalAi {
    itemconfig: Option<ItemConfig>,
    levelitems: Vec<LevelItem>,
    /// `numlevelitems`: stationary items counted at init; dropped
    /// items do not increment it (QUIRK, `be_ai_goal.c:1160`).
    numlevelitems: i32,
    /// `max_levelitems` heap capacity (libvar, default 256).
    max_levelitems: usize,
    maplocations: Vec<MapLocation>,
    campspots: Vec<CampSpot>,
    gametype: i32,
    /// `droppedweight` libvar value captured at setup (C keeps a
    /// libvar pointer, so later libvar writes show through there;
    /// here the facade re-sets via [`GoalAi::set_dropped_weight`]).
    droppedweight: f32,
    states: Vec<Option<GoalState>>,
    weights: WeightCache,
}

impl Default for GoalAi {
    fn default() -> Self {
        Self::new()
    }
}

impl GoalAi {
    pub fn new() -> GoalAi {
        GoalAi {
            itemconfig: None,
            levelitems: Vec::new(),
            numlevelitems: 0,
            max_levelitems: 256,
            maplocations: Vec::new(),
            campspots: Vec::new(),
            gametype: GT_FFA,
            droppedweight: 1000.0,
            states: vec![None; MAX_CLIENTS + 1],
            weights: WeightCache::new(),
        }
    }

    pub fn item_config(&self) -> Option<&ItemConfig> {
        self.itemconfig.as_ref()
    }

    /// Level items in C list (scan) order.
    pub fn level_items(&self) -> &[LevelItem] {
        &self.levelitems
    }

    pub fn num_level_items(&self) -> i32 {
        self.numlevelitems
    }

    pub fn map_locations(&self) -> &[MapLocation] {
        &self.maplocations
    }

    pub fn camp_spots(&self) -> &[CampSpot] {
        &self.campspots
    }

    pub fn gametype(&self) -> i32 {
        self.gametype
    }

    pub fn set_dropped_weight(&mut self, value: f32) {
        self.droppedweight = value;
    }

    /// `BotSetupGoalAI` (`be_ai_goal.c:1791`): gametype and item
    /// config filename from libvars, `droppedweight` default 1000.
    pub fn setup(&mut self, loader: &mut dyn FileLoader, libvars: &mut LibVars) -> i32 {
        self.gametype = libvars.value("g_gametype", "0") as i32;
        let filename = libvars.string("itemconfig", "items.c").to_string();
        self.droppedweight = libvars.value("droppedweight", "1000");
        match load_item_config(loader, &filename, libvars) {
            Ok(Some(config)) => {
                self.itemconfig = Some(config);
                BLERR_NOERROR
            }
            _ => {
                self.itemconfig = None;
                BLERR_CANNOTLOADITEMCONFIG
            }
        }
    }

    /// `BotShutdownGoalAI` (`be_ai_goal.c:1813`).
    pub fn shutdown(&mut self) {
        self.itemconfig = None;
        self.levelitems.clear();
        self.numlevelitems = 0;
        self.maplocations.clear();
        self.campspots.clear();
        self.states.fill(None);
        self.weights.shutdown();
    }

    /// `BotAllocGoalState`: first free handle, 0 when full.
    pub fn alloc_state(&mut self, client: i32) -> i32 {
        for (handle, slot) in self.states.iter_mut().enumerate().skip(1) {
            if slot.is_none() {
                *slot = Some(GoalState::new(client));
                return handle as i32;
            }
        }
        0
    }

    /// `BotFreeGoalState` (also frees the item weights reference).
    pub fn free_state(&mut self, handle: i32) {
        if handle > 0 && handle <= MAX_CLIENTS as i32 {
            self.states[handle as usize] = None;
        }
    }

    fn state(&self, handle: i32) -> Option<&GoalState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.states[handle as usize].as_ref()
    }

    fn state_mut(&mut self, handle: i32) -> Option<&mut GoalState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.states[handle as usize].as_mut()
    }

    /// `BotLoadItemWeights` (`be_ai_goal.c:1695`): load through
    /// the shared weight cache and build the item weight index.
    /// Loading before setup loads the weights, then fails with
    /// [`BLERR_CANNOTLOADITEMWEIGHTS`] (C checks the item config
    /// after loading). Unlike weapon weights there is no reload
    /// flag; the cache is consulted as-is.
    pub fn load_item_weights(
        &mut self,
        handle: i32,
        loader: &mut dyn FileLoader,
        filename: &str,
    ) -> i32 {
        if self.state(handle).is_none() {
            return BLERR_CANNOTLOADITEMWEIGHTS;
        }
        {
            let state = self.state_mut(handle).unwrap();
            state.weight_slot = None;
            state.weight_index = Vec::new();
        }
        let Some(slot) = self.weights.load(loader, filename, false) else {
            return BLERR_CANNOTLOADITEMWEIGHTS;
        };
        self.state_mut(handle).unwrap().weight_slot = Some(slot);
        let Some(config) = &self.itemconfig else {
            return BLERR_CANNOTLOADITEMWEIGHTS;
        };
        let index = item_weight_index(self.weights.get(slot).unwrap(), config);
        self.state_mut(handle).unwrap().weight_index = index;
        BLERR_NOERROR
    }

    /// `BotFreeItemWeights`: drop the state's weights reference
    /// (the cached file stays, as with weapon weights).
    pub fn free_item_weights(&mut self, handle: i32) {
        if let Some(state) = self.state_mut(handle) {
            state.weight_slot = None;
            state.weight_index = Vec::new();
        }
    }

    /// The state's weight config, shared with every bot using the
    /// same file (for `ScaleWeight`-style mutation).
    pub fn item_weights_mut(&mut self, handle: i32) -> Option<&mut WeightConfig> {
        let slot = self.state(handle)?.weight_slot?;
        self.weights.get_mut(slot)
    }

    /// `BotInterbreedGoalFuzzyLogic`: average the parents' weight
    /// configs into the child's (all three must have weights).
    pub fn interbreed_fuzzy(&mut self, parent1: i32, parent2: i32, child: i32) {
        let slots = (
            self.state(parent1).and_then(|s| s.weight_slot),
            self.state(parent2).and_then(|s| s.weight_slot),
            self.state(child).and_then(|s| s.weight_slot),
        );
        let (Some(p1), Some(p2), Some(c)) = slots else {
            return;
        };
        // Clone the parents so the child can be borrowed mutably;
        // in C the three configs are distinct allocations (or the
        // same cached one, where interbreeding is a no-op average).
        let (Some(w1), Some(w2)) = (self.weights.get(p1).cloned(), self.weights.get(p2).cloned())
        else {
            return;
        };
        if let Some(out) = self.weights.get_mut(c) {
            w1.interbreed(&w2, out);
        }
    }

    /// `BotMutateGoalFuzzyLogic`: `range` is ignored in C, it
    /// evolves the whole config.
    pub fn mutate_fuzzy(&mut self, handle: i32, _range: f32, random: &mut dyn FnMut() -> f32) {
        if let Some(weights) = self.item_weights_mut(handle) {
            weights.evolve(random);
        }
    }

    /// `BotSaveGoalFuzzyLogic`: empty in C.
    pub fn save_fuzzy(&self, _handle: i32, _filename: &str) {}

    // -- goal stack ---------------------------------------------------

    /// `BotResetGoalState`: clear stack and avoid list, keep the
    /// item weights (and, QUIRK, `lastreachabilityarea`).
    pub fn reset_state(&mut self, handle: i32) {
        if let Some(state) = self.state_mut(handle) {
            state.goalstack = [Goal::default(); MAX_GOALSTACK];
            state.goalstacktop = 0;
            state.avoidgoals = [0; MAX_AVOIDGOALS];
            state.avoidgoaltimes = [0.0; MAX_AVOIDGOALS];
        }
    }

    /// `BotPushGoal`: silently dropped when 7 goals are stacked.
    pub fn push_goal(&mut self, handle: i32, goal: Goal) {
        if let Some(state) = self.state_mut(handle) {
            if state.goalstacktop >= MAX_GOALSTACK - 1 {
                return;
            }
            state.goalstacktop += 1;
            state.goalstack[state.goalstacktop] = goal;
        }
    }

    /// `BotPopGoal`.
    pub fn pop_goal(&mut self, handle: i32) {
        if let Some(state) = self.state_mut(handle)
            && state.goalstacktop > 0
        {
            state.goalstacktop -= 1;
        }
    }

    /// `BotEmptyGoalStack`.
    pub fn empty_goal_stack(&mut self, handle: i32) {
        if let Some(state) = self.state_mut(handle) {
            state.goalstacktop = 0;
        }
    }

    /// `BotGetTopGoal`.
    pub fn top_goal(&self, handle: i32) -> Option<Goal> {
        let state = self.state(handle)?;
        if state.goalstacktop == 0 {
            return None;
        }
        Some(state.goalstack[state.goalstacktop])
    }

    /// `BotGetSecondGoal`.
    pub fn second_goal(&self, handle: i32) -> Option<Goal> {
        let state = self.state(handle)?;
        if state.goalstacktop <= 1 {
            return None;
        }
        Some(state.goalstack[state.goalstacktop - 1])
    }

    pub fn goal_stack_top(&self, handle: i32) -> usize {
        self.state(handle).map_or(0, |s| s.goalstacktop)
    }

    /// `BotDumpGoalStack` as lines (`"1: <name>"`, bottom first).
    pub fn dump_goal_stack(&self, handle: i32) -> Vec<String> {
        let Some(state) = self.state(handle) else {
            return Vec::new();
        };
        (1..=state.goalstacktop)
            .map(|i| format!("{}: {}", i, self.goal_name(state.goalstack[i].number)))
            .collect()
    }

    // -- avoid goals --------------------------------------------------

    /// `BotResetAvoidGoals`.
    pub fn reset_avoid_goals(&mut self, handle: i32) {
        if let Some(state) = self.state_mut(handle) {
            state.avoidgoals = [0; MAX_AVOIDGOALS];
            state.avoidgoaltimes = [0.0; MAX_AVOIDGOALS];
        }
    }

    /// `BotAddToAvoidGoals`: refresh the slot already holding
    /// `number` (even if expired; QUIRK: a fresh state holds 0 in
    /// every slot, so number 0 always matches slot 0), else take
    /// the first expired slot, else drop the add.
    fn add_to_avoid_goals(state: &mut GoalState, number: i32, avoidtime: f32, time: f32) {
        for i in 0..MAX_AVOIDGOALS {
            if state.avoidgoals[i] == number {
                state.avoidgoaltimes[i] = time + avoidtime;
                return;
            }
        }
        for i in 0..MAX_AVOIDGOALS {
            if state.avoidgoaltimes[i] < time {
                state.avoidgoals[i] = number;
                state.avoidgoaltimes[i] = time + avoidtime;
                return;
            }
        }
    }

    /// `BotRemoveFromAvoidGoals`: zero the first unexpired match.
    pub fn remove_from_avoid_goals(&mut self, handle: i32, number: i32, time: f32) {
        if let Some(state) = self.state_mut(handle) {
            for i in 0..MAX_AVOIDGOALS {
                if state.avoidgoals[i] == number && state.avoidgoaltimes[i] >= time {
                    state.avoidgoaltimes[i] = 0.0;
                    return;
                }
            }
        }
    }

    /// `BotAvoidGoalTime`: seconds remaining, 0 if not avoided.
    pub fn avoid_goal_time(&self, handle: i32, number: i32, time: f32) -> f32 {
        let Some(state) = self.state(handle) else {
            return 0.0;
        };
        for i in 0..MAX_AVOIDGOALS {
            if state.avoidgoals[i] == number && state.avoidgoaltimes[i] >= time {
                return state.avoidgoaltimes[i] - time;
            }
        }
        0.0
    }

    /// `BotSetAvoidGoalTime`: a negative `avoidtime` means the
    /// item's respawn time (default 30, minimum 10); if no level
    /// item has that number, nothing is added.
    pub fn set_avoid_goal_time(&mut self, handle: i32, number: i32, avoidtime: f32, time: f32) {
        if self.state(handle).is_none() {
            return;
        }
        let avoidtime = if avoidtime < 0.0 {
            let Some(config) = &self.itemconfig else {
                return;
            };
            let Some(item) = self.levelitems.iter().find(|li| li.number == number) else {
                return;
            };
            let mut avoidtime = config
                .items
                .get(item.iteminfo as usize)
                .map_or(0.0, |info| info.respawntime);
            if avoidtime == 0.0 {
                avoidtime = AVOID_DEFAULT_TIME;
            }
            if avoidtime < AVOID_MINIMUM_TIME {
                avoidtime = AVOID_MINIMUM_TIME;
            }
            avoidtime
        } else {
            avoidtime
        };
        let state = self.state_mut(handle).unwrap();
        Self::add_to_avoid_goals(state, number, avoidtime, time);
    }

    /// `BotDumpAvoidGoals` as lines.
    pub fn dump_avoid_goals(&self, handle: i32, time: f32) -> Vec<String> {
        let Some(state) = self.state(handle) else {
            return Vec::new();
        };
        let mut lines = Vec::new();
        for i in 0..MAX_AVOIDGOALS {
            if state.avoidgoaltimes[i] >= time {
                lines.push(format!(
                    "avoid goal {}, number {} for {} seconds",
                    self.goal_name(state.avoidgoals[i]),
                    state.avoidgoals[i],
                    state.avoidgoaltimes[i] - time
                ));
            }
        }
        lines
    }

    /// `BotGoalName`: the item info name of the first level item
    /// with `number`, "" if none (or no item config).
    pub fn goal_name(&self, number: i32) -> String {
        let Some(config) = &self.itemconfig else {
            return String::new();
        };
        for item in &self.levelitems {
            if item.number == number {
                return config
                    .items
                    .get(item.iteminfo as usize)
                    .map_or(String::new(), |info| info.name.clone());
            }
        }
        String::new()
    }

    /// Gametype item filter shared by the choosers and
    /// `BotGetLevelItemGoal` (`be_ai_goal.c:1319`).
    fn gametype_excluded(&self, flags: i32) -> bool {
        if self.gametype == GT_SINGLE_PLAYER {
            flags & IFL_NOTSINGLE != 0
        } else if self.gametype >= GT_TEAM {
            flags & IFL_NOTTEAM != 0
        } else {
            flags & IFL_NOTFREE != 0
        }
    }

    fn item_goal(&self, item: &LevelItem) -> Goal {
        let info = self
            .itemconfig
            .as_ref()
            .and_then(|c| c.items.get(item.iteminfo as usize));
        let mut flags = GFL_ITEM;
        if item.timeout != 0.0 {
            flags |= GFL_DROPPED;
        }
        if item.flags & IFL_ROAM != 0 {
            flags |= GFL_ROAM;
        }
        Goal {
            origin: item.goalorigin,
            areanum: item.goalareanum,
            mins: info.map_or([0.0; 3], |i| i.mins),
            maxs: info.map_or([0.0; 3], |i| i.maxs),
            entitynum: item.entitynum,
            number: item.number,
            flags,
            iteminfo: item.iteminfo,
        }
    }

    /// `BotGetLevelItemGoal(index, name)`: first level item (in
    /// list order, after the item numbered `index` when
    /// `index >= 0`) whose item info *name* matches
    /// case-insensitively and passes the gametype/notbot filters.
    /// Returns the item number and goal, or `None` (C -1). QUIRK:
    /// if no item has number `index`, the search finds nothing.
    pub fn level_item_goal(&self, index: i32, name: &str) -> Option<(i32, Goal)> {
        self.itemconfig.as_ref()?;
        let mut start = 0;
        if index >= 0 {
            start = self.levelitems.iter().position(|li| li.number == index)? + 1;
        }
        for item in &self.levelitems[start..] {
            if self.gametype_excluded(item.flags) || item.flags & IFL_NOTBOT != 0 {
                continue;
            }
            let info = &self.itemconfig.as_ref().unwrap().items[item.iteminfo as usize];
            if info.name.eq_ignore_ascii_case(name) {
                let mut goal = self.item_goal(item);
                // BotGetLevelItemGoal does not set GFL_ROAM.
                goal.flags = GFL_ITEM | if item.timeout != 0.0 { GFL_DROPPED } else { 0 };
                return Some((item.number, goal));
            }
        }
        None
    }

    /// `BotGetMapLocationGoal`: first location with the name
    /// (list order is reverse BSP order), +-8 box.
    pub fn map_location_goal(&self, name: &str) -> Option<Goal> {
        self.maplocations
            .iter()
            .find(|ml| ml.name.eq_ignore_ascii_case(name))
            .map(|ml| Goal {
                origin: ml.origin,
                areanum: ml.areanum,
                mins: [-8.0; 3],
                maxs: [8.0; 3],
                ..Goal::default()
            })
    }

    /// `BotGetNextCampSpotGoal(num)`: the `num`-th camp spot
    /// (0-based, negative clamps to 0) in list order; returns
    /// `num + 1` and the goal, or `None` (C 0) past the end.
    pub fn next_camp_spot_goal(&self, num: i32) -> Option<(i32, Goal)> {
        let num = num.max(0);
        self.campspots.get(num as usize).map(|cs| {
            (
                num + 1,
                Goal {
                    origin: cs.origin,
                    areanum: cs.areanum,
                    mins: [-8.0; 3],
                    maxs: [8.0; 3],
                    ..Goal::default()
                },
            )
        })
    }
}

impl GoalAi {
    /// `BotInitInfoEntities`: collect `target_location` and
    /// `info_camp` BSP entities (prepended, so list order is
    /// reverse BSP order). Camp spots in solid (area 0) are
    /// dropped; map locations are kept regardless.
    fn init_info_entities(&mut self, world: &dyn GoalWorld, entities: &[BspEntity]) {
        self.maplocations.clear();
        self.campspots.clear();
        for ent in entities {
            let Some(classname) = ent.value("classname") else {
                continue;
            };
            if classname == "target_location" {
                let origin = ent.vector("origin").unwrap_or([0.0; 3]);
                self.maplocations.insert(
                    0,
                    MapLocation {
                        origin,
                        areanum: world.point_area_num(origin),
                        name: ent.value("message").unwrap_or("").to_string(),
                    },
                );
            } else if classname == "info_camp" {
                let origin = ent.vector("origin").unwrap_or([0.0; 3]);
                let areanum = world.point_area_num(origin);
                if areanum == 0 {
                    continue;
                }
                self.campspots.insert(
                    0,
                    CampSpot {
                        origin,
                        areanum,
                        name: ent.value("message").unwrap_or("").to_string(),
                        range: ent.float("range").unwrap_or(0.0),
                        weight: ent.float("weight").unwrap_or(0.0),
                        wait: ent.float("wait").unwrap_or(0.0),
                        random: ent.float("random").unwrap_or(0.0),
                    },
                );
            }
        }
    }

    /// `BotInitLevelItems` (`be_ai_goal.c:525`): rebuild info
    /// entities and the level item list from the BSP entities.
    /// `max_levelitems` comes from the libvar (default 256); when
    /// the heap runs out mid-scan, init stops with what it has.
    pub fn init_level_items(
        &mut self,
        world: &dyn GoalWorld,
        entities: &[BspEntity],
        libvars: &mut LibVars,
    ) {
        self.init_info_entities(world, entities);
        let max_levelitems = libvars.value("max_levelitems", "256") as i32;
        self.max_levelitems = max_levelitems.max(0) as usize;
        self.levelitems.clear();
        self.numlevelitems = 0;
        let Some(config) = self.itemconfig.clone() else {
            return;
        };
        if !world.aas_loaded() {
            return;
        }
        // QUIRK: C reuses one `value` variable across the flag
        // keys and entities; an absent key inherits the previous
        // entity's value (uninitialized on the first, 0 here).
        let mut value = 0i32;
        for ent in entities {
            let Some(classname) = ent.value("classname") else {
                continue;
            };
            let spawnflags = ent.int("spawnflags").unwrap_or(0);
            let Some(iteminfo) = config.items.iter().position(|i| i.classname == classname) else {
                continue;
            };
            let info = &config.items[iteminfo];
            let Some(mut origin) = ent.vector("origin") else {
                continue;
            };
            let mut goalareanum = 0;
            if spawnflags & 1 != 0 {
                // Floating item not in water: if it is not near
                // the ground it must be reachable from a jumppad.
                if world.point_contents(origin) & CONTENTS_WATER == 0 {
                    let mut end = origin;
                    end[2] -= 32.0;
                    let trace = world.trace_bsp(
                        origin,
                        Some(info.mins),
                        Some(info.maxs),
                        end,
                        -1,
                        CONTENTS_SOLID | CONTENTS_PLAYERCLIP,
                    );
                    if trace.fraction >= 1.0 {
                        goalareanum =
                            world.best_reachable_from_jumppad_area(origin, info.mins, info.maxs);
                        if goalareanum == 0 {
                            continue;
                        }
                    }
                }
            }
            if self.levelitems.len() >= self.max_levelitems {
                return; // out of level items: C aborts init
            }
            self.numlevelitems += 1;
            let mut item = LevelItem {
                number: self.numlevelitems,
                iteminfo: iteminfo as i32,
                ..LevelItem::default()
            };
            if let Some(v) = ent.int("notfree") {
                value = v;
            }
            if value != 0 {
                item.flags |= IFL_NOTFREE;
            }
            if let Some(v) = ent.int("notteam") {
                value = v;
            }
            if value != 0 {
                item.flags |= IFL_NOTTEAM;
            }
            if let Some(v) = ent.int("notsingle") {
                value = v;
            }
            if value != 0 {
                item.flags |= IFL_NOTSINGLE;
            }
            if let Some(v) = ent.int("notbot") {
                value = v;
            }
            if value != 0 {
                item.flags |= IFL_NOTBOT;
            }
            if classname == "item_botroam" {
                item.flags |= IFL_ROAM;
                item.weight = ent.float("weight").unwrap_or(0.0);
            }
            if spawnflags & 1 == 0
                && let Some(dropped) = world.drop_to_floor(origin, info.mins, info.maxs)
            {
                origin = dropped;
            }
            item.origin = origin;
            if goalareanum != 0 {
                item.goalareanum = goalareanum;
                item.goalorigin = origin;
            } else {
                let (area, goalorigin) = world.best_reachable_area(origin, info.mins, info.maxs);
                item.goalareanum = area;
                item.goalorigin = goalorigin;
            }
            self.levelitems.insert(0, item);
        }
    }

    /// `BotUpdateEntityItems` (`be_ai_goal.c:1032`): expire
    /// dropped items, then link live `ET_ITEM` entities to level
    /// items by model index and proximity (< 30 units), creating
    /// dropped items (30s timeout) for unlinked known models.
    /// Entities still moving (`origin != lastvisorigin`) are
    /// skipped. Scan order is the caller's entity order.
    pub fn update_entity_items(&mut self, world: &dyn GoalWorld, entities: &[EntitySnapshot]) {
        let time = world.time();
        self.levelitems
            .retain(|li| li.timeout == 0.0 || li.timeout >= time);
        let Some(config) = self.itemconfig.clone() else {
            return;
        };
        for ent in entities {
            if ent.ty != ET_ITEM || ent.modelindex == 0 {
                continue;
            }
            if ent.origin != ent.lastvisorigin {
                continue;
            }
            // Already stored as a level item?
            let mut linked = false;
            if let Some(pos) = self
                .levelitems
                .iter()
                .position(|li| li.entitynum != 0 && li.entitynum == ent.num)
            {
                let iteminfo = self.levelitems[pos].iteminfo as usize;
                if config.items[iteminfo].modelindex != ent.modelindex {
                    // Entity reused for a different item: drop the
                    // level item and fall through to relinking.
                    self.levelitems.remove(pos);
                } else {
                    if ent.origin != self.levelitems[pos].origin {
                        self.levelitems[pos].origin = ent.origin;
                        let info = &config.items[iteminfo];
                        let (area, goalorigin) =
                            world.best_reachable_area(ent.origin, info.mins, info.maxs);
                        self.levelitems[pos].goalareanum = area;
                        self.levelitems[pos].goalorigin = goalorigin;
                    }
                    linked = true;
                }
            }
            if linked {
                continue;
            }
            // Link to an unlinked level item with the same model
            // nearby. QUIRK: no IFL_NOTBOT filter here.
            let mut linked = false;
            for pos in 0..self.levelitems.len() {
                let item = self.levelitems[pos];
                if item.entitynum != 0 || self.gametype_excluded(item.flags) {
                    continue;
                }
                let info = &config.items[item.iteminfo as usize];
                if info.modelindex != ent.modelindex {
                    continue;
                }
                if length(sub(item.origin, ent.origin)) < 30.0 {
                    self.levelitems[pos].entitynum = ent.num;
                    if ent.origin != item.origin {
                        self.levelitems[pos].origin = ent.origin;
                        let (area, goalorigin) =
                            world.best_reachable_area(ent.origin, info.mins, info.maxs);
                        self.levelitems[pos].goalareanum = area;
                        self.levelitems[pos].goalorigin = goalorigin;
                    }
                    linked = true;
                    break;
                }
            }
            if linked {
                continue;
            }
            let Some(iteminfo) = config
                .items
                .iter()
                .position(|i| i.modelindex == ent.modelindex)
            else {
                continue;
            };
            if self.levelitems.len() >= self.max_levelitems {
                continue;
            }
            let info = &config.items[iteminfo];
            let (goalareanum, goalorigin) =
                world.best_reachable_area(ent.origin, info.mins, info.maxs);
            // Never go for items dropped into jumppads.
            if world.area_jumppad(goalareanum) {
                continue;
            }
            self.levelitems.insert(
                0,
                LevelItem {
                    // QUIRK: numlevelitems is not incremented.
                    number: self.numlevelitems + ent.num,
                    iteminfo: iteminfo as i32,
                    origin: ent.origin,
                    goalareanum,
                    goalorigin,
                    entitynum: ent.num,
                    timeout: time + 30.0,
                    ..LevelItem::default()
                },
            );
        }
    }

    /// Shared chooser core (`BotChooseLTGItem` / `BotChooseNBGItem`
    /// differ only in the maxtime / back-trip test, applied when
    /// `nearby` is `Some((ltg, maxtime))`).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    fn choose_item(
        &mut self,
        handle: i32,
        world: &mut dyn GoalWorld,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        nearby: Option<(Option<Goal>, f32)>,
    ) -> bool {
        let Some(state) = self.state(handle) else {
            return false;
        };
        let Some(weight_slot) = state.weight_slot else {
            return false;
        };
        let client = state.client;
        let mut areanum = world.reachability_area(origin, client);
        if areanum == 0 || !world.area_reachability(areanum) {
            areanum = state.lastreachabilityarea;
        }
        self.state_mut(handle).unwrap().lastreachabilityarea = areanum;
        if areanum == 0 {
            return false;
        }
        let Some(config) = self.itemconfig.clone() else {
            return false;
        };
        let ltg_time = match &nearby {
            Some((Some(ltg), _)) => world.travel_time(areanum, origin, ltg.areanum, travelflags),
            Some((None, _)) => 99999,
            None => 0,
        };
        let time = world.time();
        let mut bestweight = 0.0f32;
        let mut bestitem: Option<LevelItem> = None;
        for item in self.levelitems.clone() {
            if self.gametype_excluded(item.flags) || item.flags & IFL_NOTBOT != 0 {
                continue;
            }
            if item.goalareanum == 0 {
                continue;
            }
            if item.entitynum == 0 && item.flags & IFL_ROAM == 0 {
                continue;
            }
            let info = &config.items[item.iteminfo as usize];
            let weightnum = self
                .state(handle)
                .and_then(|s| s.weight_index.get(info.number as usize).copied())
                .unwrap_or(-1);
            if weightnum < 0 {
                continue;
            }
            let Some(weights) = self.weights.get(weight_slot) else {
                return false;
            };
            let mut weight = weights.fuzzy_weight(inventory, weightnum);
            if item.timeout != 0.0 {
                weight += self.droppedweight;
            }
            if item.flags & IFL_ROAM != 0 {
                weight *= item.weight;
            }
            if weight <= 0.0 {
                continue;
            }
            let t = world.travel_time(areanum, origin, item.goalareanum, travelflags);
            if t <= 0 {
                continue;
            }
            if let Some((_, maxtime)) = &nearby
                // C: !(t < maxtime), NaN maxtime also excludes.
                && (t as f32) >= *maxtime
            {
                continue;
            }
            let avoidtime = self.avoid_goal_time(handle, item.number, time);
            if avoidtime - t as f32 * 0.009 > 0.0 {
                continue;
            }
            weight /= t as f32 * TRAVELTIME_SCALE;
            if weight > bestweight {
                if let Some((ltg, _)) = &nearby {
                    let mut back = 0;
                    if let Some(ltg) = ltg
                        && item.timeout == 0.0
                    {
                        back = world.travel_time(
                            item.goalareanum,
                            item.goalorigin,
                            ltg.areanum,
                            travelflags,
                        );
                    }
                    if back > ltg_time {
                        continue;
                    }
                }
                bestweight = weight;
                bestitem = Some(item);
            }
        }
        let Some(bestitem) = bestitem else {
            return false;
        };
        let goal = self.item_goal(&bestitem);
        let avoidtime = if bestitem.timeout != 0.0 {
            AVOID_DROPPED_TIME
        } else {
            let mut avoidtime = config.items[bestitem.iteminfo as usize].respawntime;
            if avoidtime == 0.0 {
                avoidtime = AVOID_DEFAULT_TIME;
            }
            if avoidtime < AVOID_MINIMUM_TIME {
                avoidtime = AVOID_MINIMUM_TIME;
            }
            avoidtime
        };
        let state = self.state_mut(handle).unwrap();
        Self::add_to_avoid_goals(state, bestitem.number, avoidtime, time);
        self.push_goal(handle, goal);
        true
    }

    /// `BotChooseLTGItem`: choose, avoid-mark and push the best
    /// long-term item goal. False when nothing qualifies (the
    /// random roam fallback is commented out in C).
    pub fn choose_ltg_item(
        &mut self,
        handle: i32,
        world: &mut dyn GoalWorld,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
    ) -> bool {
        self.choose_item(handle, world, origin, inventory, travelflags, None)
    }

    /// `BotChooseNBGItem`: like LTG, but the item must be within
    /// `maxtime` centiseconds and (when `ltg` is given and the
    /// item is not dropped) not lengthen the trip to `ltg`.
    #[allow(clippy::too_many_arguments)]
    pub fn choose_nbg_item(
        &mut self,
        handle: i32,
        world: &mut dyn GoalWorld,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        ltg: Option<Goal>,
        maxtime: f32,
    ) -> bool {
        self.choose_item(
            handle,
            world,
            origin,
            inventory,
            travelflags,
            Some((ltg, maxtime)),
        )
    }
}

/// `BotTouchingGoal`: origin inside the goal box expanded by the
/// normal presence box, bounds inclusive.
pub fn touching_goal(origin: Vec3, goal: &Goal) -> bool {
    let (boxmins, boxmaxs) = presence_type_bounding_box(PRESENCE_NORMAL);
    for i in 0..3 {
        let absmins = goal.mins[i] - boxmaxs[i] + goal.origin[i];
        let absmaxs = goal.maxs[i] - boxmins[i] + goal.origin[i];
        if origin[i] < absmins || origin[i] > absmaxs {
            return false;
        }
    }
    true
}

/// `BotItemGoalInVisButNotVisible`: the goal point is in line of
/// sight but the goal entity has not been updated for 0.5s.
/// QUIRK: the tested point is `origin + mins` (C adds `mins` to
/// itself and halves), and `viewangles` is unused in C.
/// `entity_ltime` is the goal entity's `ltime`; `None` (no such
/// entity) reads as a zeroed entity info, ltime 0.
pub fn item_goal_in_vis_but_not_visible(
    world: &dyn GoalWorld,
    viewer: i32,
    eye: Vec3,
    goal: &Goal,
    entity_ltime: Option<f32>,
) -> bool {
    if goal.flags & GFL_ITEM == 0 {
        return false;
    }
    let middle = [
        goal.origin[0] + goal.mins[0],
        goal.origin[1] + goal.mins[1],
        goal.origin[2] + goal.mins[2],
    ];
    let trace = world.trace_bsp(eye, None, None, middle, viewer, CONTENTS_SOLID);
    if trace.fraction >= 1.0 {
        if goal.entitynum <= 0 {
            return false;
        }
        if entity_ltime.unwrap_or(0.0) < world.time() - 0.5 {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// AAS-backed world queries
// ---------------------------------------------------------------------------

/// `AAS_AreaReachability(areanum)`: nonzero reachability count.
/// Area 0 and out-of-range areas answer false (C indexes the
/// settings array unchecked).
pub fn area_reachability(aas: &Aas, areanum: i32) -> bool {
    aas.settings(areanum)
        .is_some_and(|s| s.numreachableareas != 0)
}

/// `BotFuzzyPointReachabilityArea` (`be_ai_move.c:238`): the area
/// at the point if it has reachabilities, else the first such
/// area traced 4 units up, else the nearest such area traced
/// toward the 27 surrounding offsets, else the first area seen.
pub fn fuzzy_point_reachability_area(aas: &Aas, origin: Vec3) -> i32 {
    let mut firstareanum = 0;
    let areanum = aas.point_area(origin);
    if areanum != 0 {
        firstareanum = areanum;
        if area_reachability(aas, areanum) {
            return areanum;
        }
    }
    let mut end = origin;
    end[2] += 4.0;
    for (area, _) in aas.trace_areas(origin, end, 10) {
        if area_reachability(aas, area) {
            return area;
        }
    }
    let mut bestdist = 999999.0f32;
    let mut bestareanum = 0;
    for z in [1, 0, -1] {
        for x in [1, 0, -1] {
            for y in [1, 0, -1] {
                let end = [
                    origin[0] + x as f32 * 8.0,
                    origin[1] + y as f32 * 8.0,
                    origin[2] + z as f32 * 12.0,
                ];
                for (area, point) in aas.trace_areas(origin, end, 10) {
                    if area_reachability(aas, area) {
                        let dist = length(sub(point, origin));
                        if dist < bestdist {
                            bestareanum = area;
                            bestdist = dist;
                        }
                    }
                    if firstareanum == 0 {
                        firstareanum = area;
                    }
                }
            }
        }
        if bestareanum != 0 {
            return bestareanum;
        }
    }
    firstareanum
}

/// `AAS_BestReachableLinkArea` (`be_aas_reach.c:185`) over
/// [`Aas::bbox_areas`] link order: first grounded/swim area,
/// else first nonzero area.
fn best_reachable_link_area(aas: &Aas, areas: &[i32]) -> i32 {
    for &areanum in areas {
        let grounded = aas
            .settings(areanum)
            .is_some_and(|s| s.areaflags & AREA_GROUNDED != 0);
        if grounded || area_swim(aas, areanum) {
            return areanum;
        }
    }
    for &areanum in areas {
        if areanum != 0 {
            return areanum;
        }
    }
    0
}

/// `AAS_BestReachableArea` (`be_aas_reach.c:359`): fudge around
/// the point for an area, drop a crouch box 50 units, else take
/// the best area the item box overlaps. The goal origin is the
/// drop end position, the fudged start when the drop starts
/// solid, or the item origin on the overlap path.
pub fn best_reachable_area(aas: &Aas, origin: Vec3, mins: Vec3, maxs: Vec3) -> (i32, Vec3) {
    let mut start = origin;
    let mut areanum = aas.point_area(start);
    for i in 0..5 {
        if areanum != 0 {
            break;
        }
        for j in 0..5 {
            if areanum != 0 {
                break;
            }
            for k in -1..=1 {
                if areanum != 0 {
                    break;
                }
                for l in -1..=1 {
                    if areanum != 0 {
                        break;
                    }
                    start = [
                        origin[0] + j as f32 * 4.0 * k as f32,
                        origin[1] + j as f32 * 4.0 * l as f32,
                        origin[2] + i as f32 * 4.0,
                    ];
                    areanum = aas.point_area(start);
                }
            }
        }
    }
    if areanum != 0 {
        let mut end = start;
        start[2] += 0.25;
        end[2] -= 50.0;
        let trace = aas.trace_client_bbox(start, end, PRESENCE_CROUCH);
        if !trace.startsolid {
            let areanum = aas.point_area(trace.endpos);
            if areanum != 0 {
                return (areanum, trace.endpos);
            }
            // C falls through to the overlap path with goalorigin
            // already set to the trace end, then overwritten with
            // the item origin below.
        } else {
            return (areanum, start);
        }
    }
    let absmins = [
        origin[0] + mins[0],
        origin[1] + mins[1],
        origin[2] + mins[2],
    ];
    let absmaxs = [
        origin[0] + maxs[0],
        origin[1] + maxs[1],
        origin[2] + maxs[2],
    ];
    // AAS_LinkEntityClientBBox caps at MAX_AREAS (128) links.
    let areas = aas.bbox_areas(absmins, absmaxs, 128);
    (best_reachable_link_area(aas, &areas), origin)
}

/// [`GoalWorld`] over the AAS + router, for the queries M2 can
/// answer. BSP traces, point contents and drop-to-floor need the
/// BSP/entity world, so they are caller-supplied closures;
/// `reachability_area` defaults to the fuzzy point area (the full
/// `BotReachabilityArea` standing-on-entity logic belongs to the
/// move layer / facade).
pub struct AasGoalWorld<'a> {
    pub router: &'a mut Router<'a>,
    pub time: f32,
    pub trace_bsp: &'a dyn Fn(Vec3, Option<Vec3>, Option<Vec3>, Vec3, i32, i32) -> BspTrace,
    pub point_contents: &'a dyn Fn(Vec3) -> i32,
    pub drop_to_floor: &'a dyn Fn(Vec3, Vec3, Vec3) -> Option<Vec3>,
}

impl GoalWorld for AasGoalWorld<'_> {
    fn time(&self) -> f32 {
        self.time
    }
    fn reachability_area(&mut self, origin: Vec3, _client: i32) -> i32 {
        fuzzy_point_reachability_area(self.router.aas(), origin)
    }
    fn area_reachability(&self, areanum: i32) -> bool {
        area_reachability(self.router.aas(), areanum)
    }
    fn travel_time(
        &mut self,
        areanum: i32,
        origin: Vec3,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32 {
        self.router
            .travel_time_to_goal_area(areanum, Some(origin), goalareanum, travelflags)
    }
    fn point_area_num(&self, point: Vec3) -> i32 {
        self.router.aas().point_area(point)
    }
    fn point_contents(&self, point: Vec3) -> i32 {
        (self.point_contents)(point)
    }
    fn trace_bsp(
        &self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        passent: i32,
        contents: i32,
    ) -> BspTrace {
        (self.trace_bsp)(start, mins, maxs, end, passent, contents)
    }
    fn drop_to_floor(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> Option<Vec3> {
        (self.drop_to_floor)(origin, mins, maxs)
    }
    fn best_reachable_area(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> (i32, Vec3) {
        best_reachable_area(self.router.aas(), origin, mins, maxs)
    }
    fn area_jumppad(&self, areanum: i32) -> bool {
        self.router
            .aas()
            .settings(areanum)
            .is_some_and(|s| s.contents & AREACONTENTS_JUMPPAD != 0)
    }
}

// ---------------------------------------------------------------------------
// Route prediction, hide area, random goal area (be_aas_route.c)
// ---------------------------------------------------------------------------

pub const RSE_NONE: i32 = 0;
pub const RSE_NOROUTE: i32 = 1;
pub const RSE_USETRAVELTYPE: i32 = 2;
pub const RSE_ENTERCONTENTS: i32 = 4;
pub const RSE_ENTERAREA: i32 = 8;

/// `aas_predictroute_t` (`be_aas.h:212`). `numareas` is never
/// written by `AAS_PredictRoute`; it stays 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PredictRoute {
    pub endpos: Vec3,
    pub endarea: i32,
    pub stopevent: i32,
    pub endcontents: i32,
    pub endtravelflags: i32,
    pub numareas: i32,
    /// Predicted time ahead, centiseconds.
    pub time: i32,
}

/// Areas a reachability passes through (`AAS_InitReachabilityAreas`,
/// `be_aas_route.c:1147`): only barrier/water jump, walk-off-ledge
/// and grapple reachabilities trace intermediate areas, capped at
/// 32; every other travel type passes through none.
fn reachability_pass_areas(aas: &Aas, reachnum: i32) -> Vec<i32> {
    let Some(reach) = aas.reachability(reachnum) else {
        return Vec::new();
    };
    let (start, end) = match reach.traveltype & TRAVELTYPE_MASK {
        TRAVEL_BARRIERJUMP | TRAVEL_WATERJUMP => {
            let mut end = reach.start;
            end[2] = reach.end[2];
            (reach.start, end)
        }
        TRAVEL_WALKOFFLEDGE => {
            let mut start = reach.end;
            start[2] = reach.start[2];
            (start, reach.end)
        }
        TRAVEL_GRAPPLEHOOK => (reach.start, reach.end),
        _ => return Vec::new(),
    };
    aas.trace_areas(start, end, 32)
        .into_iter()
        .map(|(area, _)| area)
        .collect()
}

/// `AAS_PredictRoute` (`be_aas_route.c:1808`): walk reachabilities
/// toward the goal area until arrival, `maxareas` steps (0 =
/// numareas), `maxtime` exceeded, or a stop event. Returns the
/// route and C's qtrue/qfalse. QUIRK: the per-step area travel
/// time is always charged from the *original* `areanum`/`origin`
/// to the reachability start, not from the current area, so
/// `time` overcounts on multi-step routes; and the
/// enter-contents / travel-type-into-area stops charge that same
/// term plus the reachability time, while the other stops charge
/// nothing for the final step.
#[allow(clippy::too_many_arguments)]
pub fn predict_route(
    router: &mut Router,
    areanum: i32,
    origin: Vec3,
    goalareanum: i32,
    travelflags: i32,
    maxareas: i32,
    maxtime: i32,
    stopevent: i32,
    stopcontents: i32,
    stoptfl: i32,
    stopareanum: i32,
) -> (PredictRoute, bool) {
    let aas = router.aas();
    let numareas = aas.areas.len() as i32;
    let mut route = PredictRoute {
        endpos: origin,
        endarea: goalareanum,
        ..PredictRoute::default()
    };
    let mut curareanum = areanum;
    let mut curorigin = origin;
    let mut i = 0;
    while curareanum != goalareanum && (maxareas == 0 || i < maxareas) && i < numareas {
        i += 1;
        let reachnum =
            router.reachability_to_goal_area(curareanum, Some(curorigin), goalareanum, travelflags);
        if reachnum == 0 {
            route.stopevent = RSE_NOROUTE;
            return (route, false);
        }
        let Some(reach) = router.aas().reachability(reachnum).copied() else {
            route.stopevent = RSE_NOROUTE;
            return (route, false);
        };
        let aas = router.aas();
        if stopevent & RSE_USETRAVELTYPE != 0 {
            if travel_flag_for_type(reach.traveltype) & stoptfl != 0 {
                route.stopevent = RSE_USETRAVELTYPE;
                route.endarea = curareanum;
                route.endcontents = aas.settings(curareanum).map_or(0, |s| s.contents);
                route.endtravelflags = travel_flag_for_type(reach.traveltype);
                route.endpos = reach.start;
                return (route, true);
            }
            if area_contents_travel_flags(aas, reach.areanum) & stoptfl != 0 {
                route.stopevent = RSE_USETRAVELTYPE;
                route.endarea = reach.areanum;
                route.endcontents = aas.settings(reach.areanum).map_or(0, |s| s.contents);
                route.endtravelflags = area_contents_travel_flags(aas, reach.areanum);
                route.endpos = reach.end;
                route.time += i32::from(area_travel_time(aas, areanum, origin, reach.start));
                route.time += i32::from(reach.traveltime);
                return (route, true);
            }
        }
        let mut testareas = reachability_pass_areas(aas, reachnum);
        testareas.push(reach.areanum);
        for testareanum in testareas {
            if stopevent & RSE_ENTERCONTENTS != 0 {
                let contents = aas.settings(testareanum).map_or(0, |s| s.contents);
                if contents & stopcontents != 0 {
                    route.stopevent = RSE_ENTERCONTENTS;
                    route.endarea = testareanum;
                    route.endcontents = contents;
                    route.endpos = reach.end;
                    route.time += i32::from(area_travel_time(aas, areanum, origin, reach.start));
                    route.time += i32::from(reach.traveltime);
                    return (route, true);
                }
            }
            if stopevent & RSE_ENTERAREA != 0 && testareanum == stopareanum {
                route.stopevent = RSE_ENTERAREA;
                route.endarea = testareanum;
                route.endcontents = aas.settings(testareanum).map_or(0, |s| s.contents);
                route.endpos = reach.start;
                return (route, true);
            }
        }
        route.time += i32::from(area_travel_time(aas, areanum, origin, reach.start));
        route.time += i32::from(reach.traveltime);
        route.endarea = reach.areanum;
        route.endcontents = aas.settings(reach.areanum).map_or(0, |s| s.contents);
        route.endtravelflags = travel_flag_for_type(reach.traveltype);
        route.endpos = reach.end;
        curareanum = reach.areanum;
        curorigin = reach.end;
        if maxtime != 0 && route.time > maxtime {
            break;
        }
    }
    let reached = curareanum == goalareanum;
    (route, reached)
}

/// `AAS_ProjectPointOntoVector` (`be_aas_main.c:204`).
fn project_point_onto_vector(point: Vec3, start: Vec3, end: Vec3) -> Vec3 {
    let dir = sub(end, start);
    let len = length(dir);
    if len == 0.0 {
        return start;
    }
    let dir = [dir[0] / len, dir[1] / len, dir[2] / len];
    let p = sub(point, start);
    let d = p[0] * dir[0] + p[1] * dir[1] + p[2] * dir[2];
    [
        start[0] + dir[0] * d,
        start[1] + dir[1] * d,
        start[2] + dir[2] * d,
    ]
}

/// `AAS_NearestHideArea` (`be_aas_route.c:2088`): FIFO label
/// correcting search from `areanum` for an area not visible from
/// the enemy area. `AAS_AreaVisible` is a stub returning false in
/// C, so the first qualifying area entered wins and the
/// `besttraveltime` pruning then rejects every later candidate
/// with `t >= besttraveltime` before it is even enqueued; the
/// search still runs to exhaustion. Enemy proximity: a step whose
/// segment passes within 40 units of `enemyorigin` is rejected,
/// and moving closer to the enemy adds `(dist1 - dist2) * 10`
/// centiseconds. Times are `unsigned short` and wrap. `srcnum` /
/// `enemynum` are unused in C.
#[allow(clippy::too_many_arguments)]
pub fn nearest_hide_area(
    aas: &Aas,
    _srcnum: i32,
    origin: Vec3,
    areanum: i32,
    _enemynum: i32,
    enemyorigin: Vec3,
    enemyareanum: i32,
    travelflags: i32,
) -> i32 {
    let numareas = aas.areas.len();
    if areanum <= 0 || areanum as usize >= numareas {
        return 0;
    }
    let badtravelflags = !travelflags;
    let mut hidetraveltimes = vec![0u16; numareas];
    let mut besttraveltime = 0u16;
    let mut bestarea = 0;
    // (areanum, start, tmptraveltime); inlist mirrors C's flag.
    let mut queue: VecDeque<(i32, Vec3, u16)> = VecDeque::new();
    let mut inlist = vec![false; numareas];
    queue.push_back((areanum, origin, 0));
    inlist[areanum as usize] = true;
    while let Some((curarea, curstart, curtime)) = queue.pop_front() {
        inlist[curarea as usize] = false;
        for reach in aas.area_reachabilities(curarea) {
            if travel_flag_for_type(reach.traveltype) & badtravelflags != 0 {
                continue;
            }
            if area_contents_travel_flags(aas, reach.areanum) & badtravelflags != 0 {
                continue;
            }
            let nextareanum = reach.areanum;
            if nextareanum == enemyareanum {
                continue;
            }
            if nextareanum <= 0 || nextareanum as usize >= numareas {
                continue;
            }
            let mut t = curtime
                .wrapping_add(area_travel_time(aas, curarea, curstart, reach.start))
                .wrapping_add(reach.traveltime);
            let p = project_point_onto_vector(enemyorigin, curstart, reach.end);
            let outside = (0..3).any(|j| {
                (p[j] > curstart[j] && p[j] > reach.end[j])
                    || (p[j] < curstart[j] && p[j] < reach.end[j])
            });
            let dist2 = if outside {
                length(sub(enemyorigin, reach.end))
            } else {
                length(sub(enemyorigin, p))
            };
            if dist2 < 40.0 {
                continue;
            }
            let dist1 = length(sub(enemyorigin, curstart));
            if dist2 < dist1 {
                t = t.wrapping_add(((dist1 - dist2) * 10.0) as u16);
            }
            if besttraveltime != 0 && t >= besttraveltime {
                continue;
            }
            if hidetraveltimes[nextareanum as usize] == 0
                || hidetraveltimes[nextareanum as usize] > t
            {
                // !AAS_AreaVisible(enemyareanum, nextareanum): always.
                besttraveltime = t;
                bestarea = nextareanum;
                hidetraveltimes[nextareanum as usize] = t;
                if !inlist[nextareanum as usize] {
                    queue.push_back((nextareanum, reach.end, t));
                    inlist[nextareanum as usize] = true;
                } else if let Some(entry) =
                    queue.iter_mut().find(|(area, _, _)| *area == nextareanum)
                {
                    // C updates the queued node's time/start in place.
                    entry.1 = reach.end;
                    entry.2 = t;
                }
            }
        }
    }
    bestarea
}

/// `AAS_FaceArea` (`be_aas_reach.c:112`): fan triangulation from
/// the first edge's start vertex.
fn face_area(aas: &Aas, facenum: i32) -> f32 {
    let Some(face) = aas.face(facenum) else {
        return 0.0;
    };
    let edges = aas.face_edge_index(facenum);
    let Some(&first) = edges.first() else {
        return 0.0;
    };
    let Some(edge) = aas.edge(first.abs()) else {
        return 0.0;
    };
    let side = usize::from(first < 0);
    let Some(v) = aas.vertex(edge.v[side]) else {
        return 0.0;
    };
    let mut total = 0.0f32;
    for &edgenum in edges
        .iter()
        .skip(1)
        .take((face.numedges - 2).max(0) as usize)
    {
        let Some(edge) = aas.edge(edgenum.abs()) else {
            continue;
        };
        let side = usize::from(edgenum < 0);
        let (Some(a), Some(b)) = (aas.vertex(edge.v[side]), aas.vertex(edge.v[1 - side])) else {
            continue;
        };
        let d1 = sub(a, v);
        let d2 = sub(b, v);
        let cross = [
            d1[1] * d2[2] - d1[2] * d2[1],
            d1[2] * d2[0] - d1[0] * d2[2],
            d1[0] * d2[1] - d1[1] * d2[0],
        ];
        total += 0.5 * length(cross);
    }
    total
}

/// `AAS_AreaGroundFaceArea` (`be_aas_reach.c:538`).
pub fn area_ground_face_area(aas: &Aas, areanum: i32) -> f32 {
    aas.area_faces(areanum)
        .filter(|(_, face)| face.faceflags & FACE_GROUND != 0)
        .map(|(facenum, _)| face_area(aas, facenum.abs()))
        .sum()
}

/// `AAS_RandomGoalArea` (`be_aas_route.c:2009`): starting at
/// `numareas * random()` (truncated; `random` is C `random()`,
/// [0,1)), scan areas in increasing order (wrapping the start
/// index to 1 when out of range, QUIRK: the scan does not wrap
/// past the end, it just runs `numareas` steps with the index
/// reset to 1 whenever it leaves range) for the first reachable
/// area that is swimmable, or whose center drops a crouch box
/// onto a ground face larger than 300.
pub fn random_goal_area(
    router: &mut Router,
    areanum: i32,
    travelflags: i32,
    random: &mut dyn FnMut() -> f32,
) -> Option<(i32, Vec3)> {
    let aas = router.aas();
    if !area_reachability(aas, areanum) {
        return None;
    }
    let numareas = aas.areas.len() as i32;
    let center = aas.area_center(areanum)?;
    let mut n = (numareas as f32 * random()) as i32;
    for _ in 0..numareas {
        if n <= 0 {
            n = 1;
        }
        if n >= numareas {
            n = 1;
        }
        if area_reachability(router.aas(), n) {
            let t = router.travel_time_to_goal_area(areanum, Some(center), n, travelflags);
            if t > 0 {
                let aas = router.aas();
                if area_swim(aas, n) {
                    return Some((n, aas.area_center(n)?));
                }
                let start = aas.area_center(n)?;
                let mut end = start;
                end[2] -= 300.0;
                let trace = aas.trace_client_bbox(start, end, PRESENCE_CROUCH);
                if !trace.startsolid
                    && trace.fraction < 1.0
                    && aas.point_area(trace.endpos) == n
                    && area_ground_face_area(aas, n) > 300.0
                {
                    return Some((n, trace.endpos));
                }
            }
        }
        n += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aas::{Area, AreaSettings, Cluster, Reachability, TRAVEL_WALK};
    use crate::route::TFL_DEFAULT;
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

    /// Fake world: bot in `area`, travel times keyed (from, goal)
    /// defaulting to 100, best-reachable area = origin x as int.
    struct FakeWorld {
        time: f32,
        area: i32,
        travels: BTreeMap<(i32, i32), i32>,
        trace_fraction: f32,
        jumppad_areas: Vec<i32>,
    }

    impl Default for FakeWorld {
        fn default() -> Self {
            FakeWorld {
                time: 100.0,
                area: 1,
                travels: BTreeMap::new(),
                trace_fraction: 1.0,
                jumppad_areas: Vec::new(),
            }
        }
    }

    impl GoalWorld for FakeWorld {
        fn time(&self) -> f32 {
            self.time
        }
        fn reachability_area(&mut self, _origin: Vec3, _client: i32) -> i32 {
            self.area
        }
        fn area_reachability(&self, areanum: i32) -> bool {
            areanum != 0
        }
        fn travel_time(&mut self, from: i32, _o: Vec3, goal: i32, _f: i32) -> i32 {
            if from == goal {
                return 1;
            }
            self.travels.get(&(from, goal)).copied().unwrap_or(100)
        }
        fn point_area_num(&self, point: Vec3) -> i32 {
            point[0] as i32
        }
        fn point_contents(&self, _point: Vec3) -> i32 {
            0
        }
        fn trace_bsp(
            &self,
            _s: Vec3,
            _mi: Option<Vec3>,
            _ma: Option<Vec3>,
            end: Vec3,
            _p: i32,
            _c: i32,
        ) -> BspTrace {
            BspTrace {
                startsolid: false,
                fraction: self.trace_fraction,
                endpos: end,
            }
        }
        fn drop_to_floor(&self, origin: Vec3, _mi: Vec3, _ma: Vec3) -> Option<Vec3> {
            Some(origin)
        }
        fn best_reachable_area(&self, origin: Vec3, _mi: Vec3, _ma: Vec3) -> (i32, Vec3) {
            (origin[0] as i32, origin)
        }
        fn area_jumppad(&self, areanum: i32) -> bool {
            self.jumppad_areas.contains(&areanum)
        }
    }

    const ITEMS: &str = "\
iteminfo \"weapon_rocketlauncher\" { name \"Rocket Launcher\" model \"models/rl\" modelindex 10 type 1 index 5 respawntime 5 mins { -16, -16, -16 } maxs { 16, 16, 16 } }
iteminfo \"item_health\" { name \"Health\" modelindex 11 respawntime 35 mins { -16, -16, -16 } maxs { 16, 16, 16 } }
iteminfo \"item_botroam\" { name \"Roam\" modelindex 12 mins { -8, -8, -8 } maxs { 8, 8, 8 } }
";
    const WEIGHTS: &str = "\
weight \"weapon_rocketlauncher\" { return 100; }
weight \"item_health\" { switch (0) { case 0: return 50; default: return 0; } }
weight \"item_botroam\" { return 10; }
";

    fn bsp(pairs: &[(&str, &str)]) -> BspEntity {
        BspEntity {
            pairs: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    /// GoalAi with items at x=2 (RL, area 2) and x=3 (health,
    /// area 3), both linked to entities, weights loaded.
    fn setup_ai() -> (GoalAi, i32) {
        let mut ai = GoalAi::new();
        let mut libvars = LibVars::new();
        let mut load = loader(&[("items.c", ITEMS), ("weights.c", WEIGHTS)]);
        assert_eq!(ai.setup(&mut load, &mut libvars), BLERR_NOERROR);
        let world = FakeWorld::default();
        let entities = vec![
            bsp(&[("classname", "weapon_rocketlauncher"), ("origin", "2 0 0")]),
            bsp(&[("classname", "item_health"), ("origin", "3 0 0")]),
        ];
        ai.init_level_items(&world, &entities, &mut libvars);
        // Link both to live entities near their origins.
        let live = vec![
            EntitySnapshot {
                num: 20,
                ty: ET_ITEM,
                modelindex: 10,
                origin: [2.0, 0.0, 0.0],
                lastvisorigin: [2.0, 0.0, 0.0],
                ltime: 100.0,
            },
            EntitySnapshot {
                num: 21,
                ty: ET_ITEM,
                modelindex: 11,
                origin: [3.0, 0.0, 0.0],
                lastvisorigin: [3.0, 0.0, 0.0],
                ltime: 100.0,
            },
        ];
        ai.update_entity_items(&world, &live);
        let handle = ai.alloc_state(0);
        assert_eq!(
            ai.load_item_weights(handle, &mut load, "weights.c"),
            BLERR_NOERROR
        );
        (ai, handle)
    }

    #[test]
    fn item_config_parse_and_setup_errors() {
        let mut ai = GoalAi::new();
        let mut libvars = LibVars::new();
        let mut load = loader(&[("items.c", ITEMS)]);
        assert_eq!(ai.setup(&mut load, &mut libvars), BLERR_NOERROR);
        let config = ai.item_config().unwrap();
        assert_eq!(config.items.len(), 3);
        assert_eq!(config.items[0].classname, "weapon_rocketlauncher");
        assert_eq!(config.items[0].name, "Rocket Launcher");
        assert_eq!(config.items[0].modelindex, 10);
        assert_eq!(config.items[0].respawntime, 5.0);
        assert_eq!(config.items[0].mins, [-16.0; 3]);
        assert_eq!(config.items[2].number, 2);

        // Missing file and unknown definition both fail setup.
        let mut load = loader(&[]);
        assert_eq!(
            ai.setup(&mut load, &mut LibVars::new()),
            BLERR_CANNOTLOADITEMCONFIG
        );
        let mut load = loader(&[("items.c", "bogus { }")]);
        assert_eq!(
            ai.setup(&mut load, &mut LibVars::new()),
            BLERR_CANNOTLOADITEMCONFIG
        );
        // max_iteminfo overflow fails the load.
        let mut libvars = LibVars::new();
        libvars.set("max_iteminfo", "2");
        let mut load = loader(&[("items.c", ITEMS)]);
        assert_eq!(
            ai.setup(&mut load, &mut libvars),
            BLERR_CANNOTLOADITEMCONFIG
        );
    }

    #[test]
    fn goal_stack_and_avoid_quirks() {
        let (mut ai, handle) = setup_ai();
        let goal = |number| Goal {
            number,
            ..Goal::default()
        };
        for n in 1..=9 {
            ai.push_goal(handle, goal(n));
        }
        // Only 7 fit.
        assert_eq!(ai.goal_stack_top(handle), 7);
        assert_eq!(ai.top_goal(handle).unwrap().number, 7);
        assert_eq!(ai.second_goal(handle).unwrap().number, 6);
        ai.pop_goal(handle);
        assert_eq!(ai.top_goal(handle).unwrap().number, 6);
        ai.empty_goal_stack(handle);
        assert!(ai.top_goal(handle).is_none());
        assert!(ai.top_goal(0).is_none());
        assert!(ai.top_goal(65).is_none());

        // Avoid: set, read back remaining, remove.
        ai.set_avoid_goal_time(handle, 1, 30.0, 100.0);
        assert_eq!(ai.avoid_goal_time(handle, 1, 110.0), 20.0);
        assert_eq!(ai.avoid_goal_time(handle, 1, 131.0), 0.0);
        ai.remove_from_avoid_goals(handle, 1, 110.0);
        assert_eq!(ai.avoid_goal_time(handle, 1, 110.0), 0.0);
        // Negative time = respawn (RL 5s clamped to minimum 10).
        ai.set_avoid_goal_time(handle, 1, -1.0, 100.0);
        assert_eq!(ai.avoid_goal_time(handle, 1, 100.0), 10.0);
        // Unknown number with negative time adds nothing.
        ai.set_avoid_goal_time(handle, 99, -1.0, 100.0);
        assert_eq!(ai.avoid_goal_time(handle, 99, 100.0), 0.0);
        // QUIRK: at time 0 no slot is expired, add is dropped.
        let other = ai.alloc_state(1);
        ai.set_avoid_goal_time(other, 5, 30.0, 0.0);
        assert_eq!(ai.avoid_goal_time(other, 5, 0.0), 0.0);
        // QUIRK: goal 0 matches slot 0 of a fresh state.
        ai.set_avoid_goal_time(other, 0, 30.0, 0.0);
        assert_eq!(ai.avoid_goal_time(other, 0, 0.0), 30.0);
    }

    #[test]
    fn init_level_items_order_flags_and_info_entities() {
        let mut ai = GoalAi::new();
        let mut libvars = LibVars::new();
        libvars.set("g_gametype", "3");
        let mut load = loader(&[("items.c", ITEMS)]);
        assert_eq!(ai.setup(&mut load, &mut libvars), BLERR_NOERROR);
        let world = FakeWorld::default();
        let entities = vec![
            bsp(&[
                ("classname", "target_location"),
                ("origin", "7 0 0"),
                ("message", "Quad"),
            ]),
            bsp(&[
                ("classname", "info_camp"),
                ("origin", "8 0 0"),
                ("message", "Camp"),
                ("range", "100"),
            ]),
            bsp(&[
                ("classname", "info_camp"),
                ("origin", "0 0 0"),
                ("message", "Solid"),
            ]),
            bsp(&[
                ("classname", "weapon_rocketlauncher"),
                ("origin", "2 0 0"),
                ("notteam", "1"),
            ]),
            bsp(&[("classname", "item_health"), ("origin", "3 0 0")]),
            bsp(&[
                ("classname", "item_botroam"),
                ("origin", "4 0 0"),
                ("weight", "2.5"),
            ]),
            bsp(&[("classname", "unknown_thing"), ("origin", "5 0 0")]),
            bsp(&[("classname", "item_health")]), // no origin: skipped
        ];
        ai.init_level_items(&world, &entities, &mut libvars);
        assert_eq!(ai.num_level_items(), 3);
        // List order is reverse BSP order.
        let numbers: Vec<i32> = ai.level_items().iter().map(|li| li.number).collect();
        assert_eq!(numbers, vec![3, 2, 1]);
        let roam = ai.level_items()[0];
        assert_eq!(roam.flags & IFL_ROAM, IFL_ROAM);
        assert_eq!(roam.weight, 2.5);
        // QUIRK: notteam value leaks into later entities' flags.
        assert_eq!(ai.level_items()[1].flags & IFL_NOTTEAM, IFL_NOTTEAM);
        assert_eq!(ai.map_location_goal("quad").unwrap().areanum, 7);
        let (next, camp) = ai.next_camp_spot_goal(0).unwrap();
        assert_eq!((next, camp.areanum), (1, 8));
        assert!(ai.next_camp_spot_goal(1).is_none());
        // Team gametype excludes the notteam RL. The leaked
        // value also sets NOTSINGLE/NOTBOT on every later item
        // (absent keys keep value=1), so health is excluded in
        // every gametype.
        assert!(ai.level_item_goal(-1, "rocket launcher").is_none());
        assert_eq!(ai.level_items()[1].flags & IFL_NOTBOT, IFL_NOTBOT);
        ai.gametype = GT_FFA;
        assert!(ai.level_item_goal(-1, "HEALTH").is_none());
        // Name search (by item info name, case-insensitive,
        // index-skipping) on the clean fixture.
        let (ai, _handle) = setup_ai();
        let (number, goal) = ai.level_item_goal(-1, "HEALTH").unwrap();
        assert_eq!(number, 2);
        assert_eq!(goal.flags, GFL_ITEM);
        assert!(ai.level_item_goal(2, "Health").is_none());
        assert!(ai.level_item_goal(99, "Health").is_none());
        assert_eq!(ai.goal_name(1), "Rocket Launcher");
        assert_eq!(ai.goal_name(99), "");
    }

    #[test]
    fn update_entity_items_dropped_lifecycle() {
        let (mut ai, _handle) = setup_ai();
        let mut world = FakeWorld::default();
        // A dropped health at area 9: new level item, number =
        // numlevelitems (2) + ent (30), timeout time+30.
        let dropped = EntitySnapshot {
            num: 30,
            ty: ET_ITEM,
            modelindex: 11,
            origin: [9.0, 0.0, 0.0],
            lastvisorigin: [9.0, 0.0, 0.0],
            ltime: 100.0,
        };
        ai.update_entity_items(&world, &[dropped]);
        let item = ai.level_items()[0];
        assert_eq!(item.number, 32);
        assert_eq!(item.timeout, 130.0);
        assert_eq!(ai.num_level_items(), 2);
        // Moving entity is ignored; jumppad drop is refused.
        let moving = EntitySnapshot {
            num: 31,
            lastvisorigin: [8.0, 0.0, 0.0],
            ..dropped
        };
        ai.update_entity_items(&world, &[moving]);
        assert_eq!(ai.level_items().len(), 3);
        world.jumppad_areas = vec![9];
        let pad = EntitySnapshot { num: 32, ..dropped };
        ai.update_entity_items(&world, &[pad]);
        assert_eq!(ai.level_items().len(), 3);
        // Expiry at timeout < time.
        world.time = 131.0;
        ai.update_entity_items(&world, &[]);
        assert_eq!(ai.level_items().len(), 2);
        // Entity reuse with a different model unlinks, then the
        // entity relinks as a dropped item of the new model.
        world.time = 100.0;
        world.jumppad_areas.clear();
        let reused = EntitySnapshot {
            num: 20, // was the RL
            ty: ET_ITEM,
            modelindex: 11,
            origin: [2.0, 0.0, 0.0],
            lastvisorigin: [2.0, 0.0, 0.0],
            ltime: 100.0,
        };
        ai.update_entity_items(&world, &[reused]);
        assert!(ai.level_items().iter().all(|li| li.number != 1));
        assert_eq!(ai.level_items()[0].entitynum, 20);
        assert_eq!(ai.level_items()[0].timeout, 130.0);
    }

    #[test]
    fn choose_ltg_scores_avoid_and_pushes() {
        let (mut ai, handle) = setup_ai();
        let mut world = FakeWorld::default();
        // RL: 100/(100*.01)=100. Health (inv 0): default-case
        // quirk gives 0, so RL wins regardless.
        assert!(ai.choose_ltg_item(handle, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
        let top = ai.top_goal(handle).unwrap();
        assert_eq!(top.number, 1);
        assert_eq!(top.flags, GFL_ITEM);
        // Chosen item is avoid-marked for respawn clamped to 10.
        assert_eq!(ai.avoid_goal_time(handle, 1, 100.0), 10.0);
        // Immediate re-choose: RL avoid 10 - 100*0.009 = 9.1 > 0,
        // skipped; health weight 0 at inventory 0: no goal.
        assert!(!ai.choose_ltg_item(handle, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
        // Health inventory past case 0 interpolates toward the
        // default... value 1 is between case 0 and default, and
        // the default wins outright (weight quirk): still 0.
        // Give health a real chance by moving time past avoid and
        // making RL unreachable.
        world.time = 200.0;
        world.travels.insert((1, 2), 0);
        assert!(!ai.choose_ltg_item(handle, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
        // No weights / bad handle / solid area all fail.
        let bare = ai.alloc_state(2);
        assert!(!ai.choose_ltg_item(bare, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
        assert!(!ai.choose_ltg_item(0, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
        world.area = 0;
        let fresh = ai.alloc_state(3);
        let mut load = loader(&[("weights.c", WEIGHTS)]);
        assert_eq!(
            ai.load_item_weights(fresh, &mut load, "weights.c"),
            BLERR_NOERROR
        );
        assert!(!ai.choose_ltg_item(fresh, &mut world, [0.0; 3], &[0], TFL_DEFAULT));
    }

    #[test]
    fn choose_nbg_maxtime_and_back_trip() {
        let (mut ai, handle) = setup_ai();
        let mut world = FakeWorld::default();
        world.travels.insert((1, 2), 50); // RL near
        world.travels.insert((1, 3), 50); // health near
        let ltg = Goal {
            areanum: 9,
            ..Goal::default()
        };
        world.travels.insert((1, 9), 100); // direct to LTG
        world.travels.insert((2, 9), 150); // RL detours: back > direct
        world.travels.insert((3, 9), 80);
        // RL scores highest but fails the back-trip; health
        // weight is 0 (default quirk), so nothing is chosen.
        assert!(!ai.choose_nbg_item(
            handle,
            &mut world,
            [0.0; 3],
            &[0],
            TFL_DEFAULT,
            Some(ltg),
            1000.0
        ));
        // Without an LTG the back-trip is 0 <= 99999: RL chosen.
        assert!(ai.choose_nbg_item(
            handle,
            &mut world,
            [0.0; 3],
            &[0],
            TFL_DEFAULT,
            None,
            1000.0
        ));
        assert_eq!(ai.top_goal(handle).unwrap().number, 1);
        // maxtime is strict: t == maxtime is excluded. (Avoid
        // from the last choose has expired by t=200.)
        world.time = 200.0;
        assert!(!ai.choose_nbg_item(handle, &mut world, [0.0; 3], &[0], TFL_DEFAULT, None, 50.0));
        assert!(ai.choose_nbg_item(handle, &mut world, [0.0; 3], &[0], TFL_DEFAULT, None, 51.0));
    }

    #[test]
    fn touching_and_vis_quirks() {
        let goal = Goal {
            origin: [100.0, 0.0, 0.0],
            mins: [-16.0; 3],
            maxs: [16.0; 3],
            entitynum: 5,
            flags: GFL_ITEM,
            ..Goal::default()
        };
        // absmins x = 100-16-15=69, absmaxs x = 100+16+15=131.
        assert!(touching_goal([69.0, 0.0, 0.0], &goal));
        assert!(touching_goal([131.0, 31.0, 40.0], &goal));
        assert!(!touching_goal([68.0, 0.0, 0.0], &goal));
        assert!(!touching_goal([100.0, 0.0, 41.0], &goal));

        let world = FakeWorld::default(); // trace fraction 1, t=100
        assert!(item_goal_in_vis_but_not_visible(
            &world,
            0,
            [0.0; 3],
            &goal,
            Some(99.0)
        ));
        assert!(!item_goal_in_vis_but_not_visible(
            &world,
            0,
            [0.0; 3],
            &goal,
            Some(99.9)
        ));
        let noent = Goal {
            entitynum: 0,
            ..goal
        };
        assert!(!item_goal_in_vis_but_not_visible(
            &world,
            0,
            [0.0; 3],
            &noent,
            Some(0.0)
        ));
        let blocked = FakeWorld {
            trace_fraction: 0.5,
            ..FakeWorld::default()
        };
        assert!(!item_goal_in_vis_but_not_visible(
            &blocked,
            0,
            [0.0; 3],
            &goal,
            Some(0.0)
        ));
    }

    /// Chain 1 -> 2 -> 3 in one cluster (route.rs test shape).
    fn chain_aas() -> Aas {
        let settings = |clusterareanum, num, first| AreaSettings {
            contents: 0,
            areaflags: AREA_GROUNDED,
            presencetype: PRESENCE_NORMAL | PRESENCE_CROUCH,
            cluster: 1,
            clusterareanum,
            numreachableareas: num,
            firstreachablearea: first,
        };
        let reach = |areanum, start, end, traveltime| Reachability {
            areanum,
            facenum: 0,
            edgenum: 0,
            start,
            end,
            traveltype: TRAVEL_WALK,
            traveltime,
        };
        Aas {
            areas: (0..4)
                .map(|i| Area {
                    areanum: i,
                    center: [i as f32 * 100.0, 0.0, 0.0],
                    ..Area::default()
                })
                .collect(),
            area_settings: vec![
                AreaSettings::default(),
                settings(0, 1, 1),
                settings(1, 2, 2),
                settings(2, 1, 4),
            ],
            reachability: vec![
                Reachability::default(),
                reach(2, [0.0; 3], [100.0, 0.0, 0.0], 100),
                reach(1, [100.0, 0.0, 0.0], [0.0; 3], 100),
                reach(3, [100.0, 0.0, 0.0], [200.0, 0.0, 0.0], 100),
                reach(2, [200.0, 0.0, 0.0], [100.0, 0.0, 0.0], 100),
            ],
            clusters: vec![
                Cluster::default(),
                Cluster {
                    numareas: 3,
                    numreachabilityareas: 3,
                    numportals: 0,
                    firstportal: 0,
                },
            ],
            ..Aas::default()
        }
    }

    #[test]
    fn predict_route_and_hide_area() {
        let aas = chain_aas();
        let mut router = Router::new(&aas);
        let (route, ok) = predict_route(
            &mut router,
            1,
            [0.0; 3],
            3,
            TFL_DEFAULT,
            0,
            0,
            RSE_NONE,
            0,
            0,
            0,
        );
        assert!(ok);
        assert_eq!(route.endarea, 3);
        assert_eq!(route.endpos, [200.0, 0.0, 0.0]);
        // Step times: area time 1->reach start (0) + 100, then
        // QUIRK area time from original area 1 to second reach
        // start (100,0,0): area_travel_time charges by distance
        // in area 1... exact value pinned by route.rs; here just
        // require it exceeds the two reach times.
        assert!(route.time > 200);
        // Stop on entering area 2.
        let (route, ok) = predict_route(
            &mut router,
            1,
            [0.0; 3],
            3,
            TFL_DEFAULT,
            0,
            0,
            RSE_ENTERAREA,
            0,
            0,
            2,
        );
        assert!(ok);
        assert_eq!(route.stopevent, RSE_ENTERAREA);
        assert_eq!(route.endarea, 2);
        assert_eq!(route.time, 0);
        // No route under empty travel flags.
        let (route, ok) = predict_route(&mut router, 1, [0.0; 3], 3, 0, 0, 0, RSE_NONE, 0, 0, 0);
        assert!(!ok);
        assert_eq!(route.stopevent, RSE_NOROUTE);
        // Already there.
        let (_, ok) = predict_route(
            &mut router,
            3,
            [200.0, 0.0, 0.0],
            3,
            TFL_DEFAULT,
            0,
            0,
            RSE_NONE,
            0,
            0,
            0,
        );
        assert!(ok);

        // Hide: enemy in area 3 at (200,0,0); first area entered
        // from 1 is 2, but its segment end (100,0,0) is 100 from
        // the enemy and the projection is outside, dist2=100.
        assert_eq!(
            nearest_hide_area(&aas, 0, [0.0; 3], 1, 1, [200.0, 0.0, 0.0], 3, TFL_DEFAULT),
            2
        );
        // Enemy right at the segment: dist2 < 40 rejects the only
        // step, no hide area.
        assert_eq!(
            nearest_hide_area(&aas, 0, [0.0; 3], 1, 1, [50.0, 0.0, 0.0], 3, TFL_DEFAULT),
            0
        );
        // Random goal: start index 0 -> n=1 == areanum, travel
        // time 1 > 0, not swim, center trace: no BSP tree in the
        // fixture so trace starts... point_area is 0, ground face
        // area 0: rejected; scans on without finding one.
        let mut router = Router::new(&aas);
        assert!(random_goal_area(&mut router, 1, TFL_DEFAULT, &mut || 0.0).is_none());
    }
}
