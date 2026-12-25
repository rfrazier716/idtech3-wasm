//! The botlib instance facade (M3): one instantiable replacement
//! for C botlib's process singleton.
//!
//! C botlib keeps one `aasworld`, one routing cache set, one
//! character cache, and handle tables sized `MAX_CLIENTS + 1`
//! (`docs/botlib-architecture.md`, "State and randomness"), so two
//! implementations cannot drive different bots in one match.
//! [`BotLibInstance`] owns the same state as values — AAS world,
//! router state, goal/move/chat/weapon AI, character cache,
//! per-client elementary actions, entity projection, libvars, and
//! a per-instance [`BotRng`] — with no globals, so the mixed-lib
//! dispatch (`crate::dispatch`) can run one Rust instance beside
//! the C singleton and route per bot slot.
//!
//! The method surface mirrors the `botlib_export` table
//! (`engine/code/botlib/botlib.h`) as far as trap dispatch needs
//! it. Host services C reached through `botlib_import` — file
//! bytes, BSP traces, point contents, PVS, entity data, model
//! bounds, client commands — come through [`BotHost`], supplied
//! per call so the instance itself holds no host reference.
//!
//! Named divergences from C, all recorded in
//! `docs/botlib-m3-decision-layer.md`: forced reachability/cluster
//! derivation is not ported (precompiled `.aas` trusted, M2);
//! `Test` is the debug entry and answers 0; debug polygons are a
//! host concern and not modeled; entity area/BSP-leaf links are
//! not maintained (queries that read them go through the host
//! trace instead).

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

pub use script::FileLoader;

use crate::Vec3;
use crate::aas::{Aas, AreaInfo, Error as AasError};
use crate::character::{CharacterCache, MAX_CLIENTS};
use crate::chat::{BotMatch, ChatAi, ChatState, ConsoleMessage};
use crate::config::LibVars;
use crate::ea::{BotInput, ElementaryActions};
use crate::genetic;
use crate::goal::{self, BspEntity, EntitySnapshot, Goal, GoalAi, GoalWorld};
use crate::move_ai::{
    EntTrace, InitMove, MoveAi, MoveGoal, MoveLibVars, MoveResult, MoveStatePool, MoveWorld,
};
use crate::movement::{
    self, AasTrace, BspTrace, ClientMove, LadderFace, MovementWorld, PhysSettings, PredictParams,
};
use crate::rng::BotRng;
use crate::route::{Router, RouterState};
use crate::weapon::{WeaponAi, WeaponInfo};

/// `BLERR_*` (`botlib.h:67-79`).
pub const BLERR_NOERROR: i32 = 0;
pub const BLERR_LIBRARYNOTSETUP: i32 = 1;
pub const BLERR_INVALIDENTITYNUMBER: i32 = 2;
pub const BLERR_NOAASFILE: i32 = 3;
pub const BLERR_CANNOTOPENAASFILE: i32 = 4;
pub const BLERR_WRONGAASFILEID: i32 = 5;
pub const BLERR_WRONGAASFILEVERSION: i32 = 6;
pub const BLERR_CANNOTREADAASLUMP: i32 = 7;
pub const BLERR_CANNOTLOADICHAT: i32 = 8;

/// `SOLID_BSP` / `SOLID_BBOX` (`bg_public.h`).
const SOLID_BSP: i32 = 0xffffff;
const SOLID_BBOX: i32 = -1;
/// `ENTITYNUM_WORLD` / `ENTITYNUM_NONE` (`q_shared.h`).
const ENTITYNUM_WORLD: i32 = 1022;
#[cfg(test)]
const ENTITYNUM_NONE: i32 = 1023;

/// Host services, the `botlib_import` table (`botlib.h:170-205`)
/// minus memory and debug drawing. File names arrive as botlib
/// names them: config files are already resolved under
/// `botfiles/` (C's `PC_SetBaseFolder(BOTFILESBASEFOLDER)`), the
/// `.aas` file as `maps/<map>.aas`.
pub trait BotHost: FileLoader {
    /// `botimport.Trace`: box sweep through the BSP world.
    /// `None` mins/maxs is C's `NULL` point trace.
    fn trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> HostTrace;
    /// `botimport.EntityTrace`: box sweep against one entity.
    fn entity_trace(
        &mut self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        entity: i32,
        content_mask: i32,
    ) -> HostTrace;
    /// `botimport.PointContents`.
    fn point_contents(&mut self, point: Vec3) -> i32;
    /// `botimport.inPVS`.
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;
    /// `botimport.BSPEntityData`: the map entity string.
    fn bsp_entity_data(&mut self) -> Vec<u8>;
    /// `botimport.BSPModelMinsMaxsOrigin`: (mins, maxs, origin).
    fn model_bounds(&mut self, model: i32, angles: Vec3) -> (Vec3, Vec3, Vec3);
    /// `botimport.BotClientCommand`.
    fn client_command(&mut self, client: i32, command: &str);
}

/// `bsp_trace_t` as the host answers it (the fields
/// `BotImport_Trace` copies, `sv_bot_rust.c` `CopyTrace`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostTrace {
    pub all_solid: bool,
    pub start_solid: bool,
    pub fraction: f32,
    pub end_pos: Vec3,
    pub plane_dist: f32,
    pub plane_normal: Vec3,
    pub surface_flags: i32,
    pub entity: i32,
}

/// `bot_entitystate_t` (`botlib.h:146-167`), the guest's entity
/// projection input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityState {
    pub ty: i32,
    pub flags: i32,
    pub origin: Vec3,
    pub angles: Vec3,
    pub old_origin: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub groundent: i32,
    pub solid: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub frame: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
}

/// `aas_entityinfo_t` (`be_aas.h:123-148`), the stored projection.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EntityInfo {
    pub valid: bool,
    pub ty: i32,
    pub flags: i32,
    pub ltime: f32,
    pub update_time: f32,
    pub number: i32,
    pub origin: Vec3,
    pub angles: Vec3,
    pub old_origin: Vec3,
    pub lastvisorigin: Vec3,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub groundent: i32,
    pub solid: i32,
    pub modelindex: i32,
    pub modelindex2: i32,
    pub frame: i32,
    pub event: i32,
    pub event_parm: i32,
    pub powerups: i32,
    pub weapon: i32,
    pub legs_anim: i32,
    pub torso_anim: i32,
}

/// `aas_altroutegoal_t` (`be_aas.h:197-203`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AltRouteGoal {
    pub origin: Vec3,
    pub areanum: i32,
    pub starttraveltime: u16,
    pub goaltraveltime: u16,
    pub extratraveltime: u16,
}

/// Loader wrapper resolving config names under `botfiles/`, as
/// `PC_LoadSourceHandle` does after `PC_SetBaseFolder`.
struct BotFilesLoader<'h> {
    host: &'h mut dyn BotHost,
}

impl FileLoader for BotFilesLoader<'_> {
    fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
        if filename.starts_with("botfiles/") || filename.starts_with("maps/") {
            self.host.load(filename)
        } else {
            let path = alloc::format!("botfiles/{filename}");
            self.host.load(&path)
        }
    }
}

/// One botlib instance. Construct, [`BotLibInstance::setup`],
/// [`BotLibInstance::load_map`], then serve traps; the dispatch
/// layer owns routing and handle mapping.
pub struct BotLibInstance {
    libvars: LibVars,
    setup_done: bool,
    time: f32,
    num_frames: i32,
    max_clients: i32,
    max_entities: i32,
    aas: Option<Box<Aas>>,
    router_state: Option<RouterState>,
    aas_loaded: bool,
    aas_initialized: bool,
    bsp_entities: Vec<BspEntity>,
    entities: Vec<EntityInfo>,
    characters: CharacterCache,
    goal: GoalAi,
    weapon: WeaponAi,
    chat: ChatAi,
    chat_states: Vec<Option<ChatState>>,
    move_states: MoveStatePool,
    ea: Vec<ElementaryActions>,
    modeltypes: [i32; crate::move_ai::MAX_MODELS],
    rng: BotRng,
}

impl Default for BotLibInstance {
    fn default() -> Self {
        Self::new(BotRng::default())
    }
}

impl BotLibInstance {
    pub fn new(rng: BotRng) -> BotLibInstance {
        BotLibInstance {
            libvars: LibVars::new(),
            setup_done: false,
            time: 0.0,
            num_frames: 0,
            max_clients: 128,
            max_entities: 1024,
            aas: None,
            router_state: None,
            aas_loaded: false,
            aas_initialized: false,
            bsp_entities: Vec::new(),
            entities: Vec::new(),
            characters: CharacterCache::new(),
            goal: GoalAi::new(),
            weapon: WeaponAi::new(),
            chat: ChatAi::new(),
            chat_states: (0..=MAX_CLIENTS).map(|_| None).collect(),
            move_states: MoveStatePool::new(),
            ea: vec![ElementaryActions::new(); MAX_CLIENTS + 1],
            modeltypes: [0; crate::move_ai::MAX_MODELS],
            rng,
        }
    }

    pub fn rng_mut(&mut self) -> &mut BotRng {
        &mut self.rng
    }

    pub fn is_setup(&self) -> bool {
        self.setup_done
    }

    pub fn time(&self) -> f32 {
        self.time
    }

    fn reload_characters(&self) -> bool {
        self.libvars.get_value("bot_reloadcharacters") != 0.0
    }

    fn phys_settings(&self) -> PhysSettings {
        let d = PhysSettings::DEFAULT;
        let v = |name: &str, default: f32| self.libvars.get(name).map_or(default, |var| var.value);
        PhysSettings {
            gravity_direction: d.gravity_direction,
            friction: v("phys_friction", d.friction),
            stopspeed: v("phys_stopspeed", d.stopspeed),
            gravity: v("phys_gravity", d.gravity),
            waterfriction: v("phys_waterfriction", d.waterfriction),
            watergravity: v("phys_watergravity", d.watergravity),
            maxvelocity: v("phys_maxvelocity", d.maxvelocity),
            maxwalkvelocity: v("phys_maxwalkvelocity", d.maxwalkvelocity),
            maxcrouchvelocity: v("phys_maxcrouchvelocity", d.maxcrouchvelocity),
            maxswimvelocity: v("phys_maxswimvelocity", d.maxswimvelocity),
            walkaccelerate: v("phys_walkaccelerate", d.walkaccelerate),
            airaccelerate: v("phys_airaccelerate", d.airaccelerate),
            swimaccelerate: v("phys_swimaccelerate", d.swimaccelerate),
            maxstep: v("phys_maxstep", d.maxstep),
            maxsteepness: v("phys_maxsteepness", d.maxsteepness),
            maxwaterjump: v("phys_maxwaterjump", d.maxwaterjump),
            maxbarrier: v("phys_maxbarrier", d.maxbarrier),
            jumpvel: v("phys_jumpvel", d.jumpvel),
            falldelta5: v("phys_falldelta5", d.falldelta5),
            falldelta10: v("phys_falldelta10", d.falldelta10),
        }
    }

    fn move_libvars(&self) -> MoveLibVars {
        let d = MoveLibVars::default();
        let v = |name: &str, default: f32| self.libvars.get(name).map_or(default, |var| var.value);
        let s = |name: &str, default: &str| {
            self.libvars
                .get(name)
                .map_or_else(|| default.to_string(), |var| var.string.clone())
        };
        MoveLibVars {
            sv: crate::movement::AiMoveLibVars {
                sv_maxstep: v("sv_step", d.sv.sv_maxstep),
                sv_maxbarrier: v("sv_maxbarrier", d.sv.sv_maxbarrier),
                sv_gravity: v("sv_gravity", d.sv.sv_gravity),
            },
            weapindex_rocketlauncher: v("weapindex_rocketlauncher", d.weapindex_rocketlauncher),
            weapindex_bfg10k: v("weapindex_bfg10k", d.weapindex_bfg10k),
            weapindex_grapple: v("weapindex_grapple", d.weapindex_grapple),
            entitytypemissile: v("entitytypemissile", d.entitytypemissile),
            offhandgrapple: v("offhandgrapple", d.offhandgrapple),
            cmd_grappleon: s("cmd_grappleon", &d.cmd_grappleon),
            cmd_grappleoff: s("cmd_grappleoff", &d.cmd_grappleoff),
        }
    }

    /// Take the router out for one operation, run `f`, put the
    /// state back. `None` when no map is loaded.
    fn with_router<R>(&mut self, f: impl FnOnce(&mut Router) -> R) -> Option<R> {
        let aas = self.aas.as_deref()?;
        let state = self.router_state.take()?;
        let mut router = Router::with_state(aas, state);
        let out = f(&mut router);
        self.router_state = Some(router.into_state());
        Some(out)
    }

    // ---- lifecycle (be_interface.c) ----

    /// `BotLibSetup`: AAS/EA/weapon/goal/chat/move setup in C's
    /// order; the first error wins and the instance stays
    /// not-setup, as C's `botlibsetup` flag does.
    pub fn setup(&mut self, host: &mut dyn BotHost) -> i32 {
        self.max_clients = self.libvars.value("maxclients", "128") as i32;
        self.max_entities = self.libvars.value("maxentities", "1024") as i32;
        if self.entities.len() != self.max_entities.max(0) as usize {
            self.entities = vec![EntityInfo::default(); self.max_entities.max(0) as usize];
        }
        let mut loader = BotFilesLoader { host };
        let err = self.weapon.setup(&mut loader, &mut self.libvars);
        if err != BLERR_NOERROR {
            return err;
        }
        let err = self.goal.setup(&mut loader, &mut self.libvars);
        if err != BLERR_NOERROR {
            return err;
        }
        let (chat, _errors) = ChatAi::setup(&mut loader, &mut self.libvars);
        self.chat = chat;
        self.setup_done = true;
        BLERR_NOERROR
    }

    /// `BotLibShutdown`.
    pub fn shutdown(&mut self) -> i32 {
        if !self.setup_done {
            return BLERR_LIBRARYNOTSETUP;
        }
        self.chat = ChatAi::new();
        for state in self.chat_states.iter_mut() {
            *state = None;
        }
        self.move_states = MoveStatePool::new();
        self.goal.shutdown();
        self.weapon.shutdown();
        self.characters.shutdown();
        self.aas = None;
        self.router_state = None;
        self.aas_loaded = false;
        self.aas_initialized = false;
        self.bsp_entities.clear();
        self.ea = vec![ElementaryActions::new(); MAX_CLIENTS + 1];
        self.libvars.clear();
        self.setup_done = false;
        BLERR_NOERROR
    }

    /// `BotLibVarSet`.
    pub fn libvar_set(&mut self, name: &str, value: &str) -> i32 {
        self.libvars.set(name, value);
        BLERR_NOERROR
    }

    /// `BotLibVarGet`: the string value, `""` when unset.
    pub fn libvar_get(&self, name: &str) -> &str {
        self.libvars.get_string(name)
    }

    /// `BotLibStartFrame`: stamp time, invalidate entities,
    /// finish AAS init (routing state built here, as
    /// `AAS_ContinueInit` does on the first frame after load).
    pub fn start_frame(&mut self, time: f32) -> i32 {
        if !self.setup_done {
            return BLERR_LIBRARYNOTSETUP;
        }
        self.time = time;
        for entity in self.entities.iter_mut() {
            entity.valid = false;
        }
        if self.aas_loaded && !self.aas_initialized {
            if self.router_state.is_none()
                && let Some(aas) = self.aas.as_deref()
            {
                self.router_state = Some(RouterState::new(aas));
            }
            self.aas_initialized = true;
        }
        self.num_frames += 1;
        BLERR_NOERROR
    }

    /// `BotLibLoadMap`: parse `maps/<map>.aas` (BSP checksum from
    /// the `sv_mapChecksum` libvar), parse the BSP entity string,
    /// init level items and brush model types. A null/empty map
    /// name is C's no-op success.
    pub fn load_map(&mut self, host: &mut dyn BotHost, mapname: Option<&str>) -> i32 {
        if !self.setup_done {
            return BLERR_LIBRARYNOTSETUP;
        }
        let Some(mapname) = mapname.filter(|name| !name.is_empty()) else {
            return BLERR_NOERROR;
        };
        self.aas_initialized = false;
        self.router_state = None;
        let path = alloc::format!("maps/{mapname}.aas");
        let Some(bytes) = host.load(&path) else {
            self.aas_loaded = false;
            return BLERR_CANNOTOPENAASFILE;
        };
        let checksum = self
            .libvars
            .get_string("sv_mapChecksum")
            .parse::<i32>()
            .unwrap_or(0);
        let aas = match Aas::parse_checked(&bytes, checksum) {
            Ok(aas) => aas,
            Err(AasError::BadIdent(_)) => {
                self.aas_loaded = false;
                return BLERR_WRONGAASFILEID;
            }
            Err(AasError::BadVersion(_)) | Err(AasError::BspChecksumMismatch { .. }) => {
                self.aas_loaded = false;
                return BLERR_WRONGAASFILEVERSION;
            }
            Err(_) => {
                self.aas_loaded = false;
                return BLERR_CANNOTREADAASLUMP;
            }
        };
        self.libvars.apply_phys_rs_defaults();
        self.bsp_entities = parse_bsp_entities(&host.bsp_entity_data());
        self.aas = Some(Box::new(aas));
        self.aas_loaded = true;
        for entity in self.entities.iter_mut() {
            *entity = EntityInfo::default();
        }
        self.num_frames = 0;
        self.init_level_items(host);
        self.set_brush_model_types(host);
        BLERR_NOERROR
    }

    /// `BotLibUpdateEntity`. `None` state unlinks (valid cleared).
    pub fn update_entity(
        &mut self,
        host: &mut dyn BotHost,
        entnum: i32,
        state: Option<&EntityState>,
    ) -> i32 {
        if !self.setup_done {
            return BLERR_LIBRARYNOTSETUP;
        }
        if entnum < 0 || entnum >= self.max_entities {
            return BLERR_INVALIDENTITYNUMBER;
        }
        if !self.aas_loaded {
            return BLERR_NOAASFILE;
        }
        let Some(state) = state else {
            if let Some(entity) = self.entities.get_mut(entnum as usize) {
                entity.valid = false;
            }
            return BLERR_NOERROR;
        };
        let model_bounds = if state.solid == SOLID_BSP {
            let (mins, maxs, _origin) = host.model_bounds(state.modelindex, state.angles);
            Some((mins, maxs))
        } else {
            None
        };
        let time = self.time;
        let entity = &mut self.entities[entnum as usize];
        entity.update_time = time - entity.ltime;
        entity.ty = state.ty;
        entity.flags = state.flags;
        entity.ltime = time;
        entity.lastvisorigin = entity.origin;
        entity.old_origin = state.old_origin;
        entity.solid = state.solid;
        entity.groundent = state.groundent;
        entity.modelindex = state.modelindex;
        entity.modelindex2 = state.modelindex2;
        entity.frame = state.frame;
        entity.event = state.event;
        entity.event_parm = state.event_parm;
        entity.powerups = state.powerups;
        entity.weapon = state.weapon;
        entity.legs_anim = state.legs_anim;
        entity.torso_anim = state.torso_anim;
        entity.number = entnum;
        entity.valid = true;
        if let Some((mins, maxs)) = model_bounds {
            entity.angles = state.angles;
            entity.mins = mins;
            entity.maxs = maxs;
        } else if state.solid == SOLID_BBOX {
            entity.mins = state.mins;
            entity.maxs = state.maxs;
            entity.angles = state.angles;
        }
        entity.origin = state.origin;
        BLERR_NOERROR
    }

    /// `Test` (debug entry): no-op success in this port.
    pub fn test(&mut self) -> i32 {
        0
    }

    // ---- AAS queries ----

    pub fn aas_initialized(&self) -> bool {
        self.aas_initialized
    }

    pub fn aas_time(&self) -> f32 {
        self.time
    }

    pub fn aas_point_area_num(&self, point: Vec3) -> i32 {
        self.aas.as_deref().map_or(0, |aas| aas.point_area(point))
    }

    pub fn aas_point_reachability_area_index(&self, point: Vec3) -> i32 {
        // AAS_PointReachabilityAreaIndex: the reachability area
        // index of the point's area, 0 when none.
        let Some(aas) = self.aas.as_deref() else {
            return 0;
        };
        let areanum = aas.point_area(point);
        aas.settings(areanum)
            .map_or(0, |settings| settings.firstreachablearea)
    }

    pub fn aas_bbox_areas(&self, mins: Vec3, maxs: Vec3, maxareas: i32) -> Vec<i32> {
        self.aas.as_deref().map_or_else(Vec::new, |aas| {
            aas.bbox_areas(mins, maxs, maxareas.max(0) as usize)
        })
    }

    pub fn aas_area_info(&self, areanum: i32) -> Option<AreaInfo> {
        self.aas.as_deref().and_then(|aas| aas.area_info(areanum))
    }

    pub fn aas_entity_info(&self, entnum: i32) -> EntityInfo {
        if !self.aas_initialized || entnum < 0 || entnum >= self.max_entities {
            return EntityInfo::default();
        }
        self.entities
            .get(entnum as usize)
            .copied()
            .unwrap_or_default()
    }

    pub fn aas_presence_type_bounding_box(&self, presencetype: i32) -> (Vec3, Vec3) {
        movement::presence_type_bounding_box(presencetype)
    }

    pub fn aas_trace_areas(&self, start: Vec3, end: Vec3, maxareas: i32) -> Vec<(i32, Vec3)> {
        self.aas.as_deref().map_or_else(Vec::new, |aas| {
            aas.trace_areas(start, end, maxareas.max(0) as usize)
        })
    }

    pub fn aas_point_contents(&self, host: &mut dyn BotHost, point: Vec3) -> i32 {
        host.point_contents(point)
    }

    pub fn aas_next_bsp_entity(&self, ent: i32) -> i32 {
        let next = ent + 1;
        if next >= 1 && (next as usize) < self.bsp_entities.len() {
            next
        } else {
            0
        }
    }

    fn bsp_entity(&self, ent: i32) -> Option<&BspEntity> {
        if ent <= 0 {
            return None;
        }
        self.bsp_entities.get(ent as usize)
    }

    pub fn aas_value_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<&str> {
        // C compares keys case-sensitively here (strcmp).
        self.bsp_entity(ent)?
            .pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub fn aas_vector_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<Vec3> {
        self.bsp_entity(ent)?.vector(key)
    }

    pub fn aas_float_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<f32> {
        self.bsp_entity(ent)?.float(key)
    }

    pub fn aas_int_for_bsp_epair_key(&self, ent: i32, key: &str) -> Option<i32> {
        self.bsp_entity(ent)?.int(key)
    }

    pub fn aas_area_reachability(&self, areanum: i32) -> bool {
        self.aas
            .as_deref()
            .is_some_and(|aas| goal::area_reachability(aas, areanum))
    }

    pub fn aas_area_travel_time_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> i32 {
        self.with_router(|router| {
            router.travel_time_to_goal_area(areanum, origin, goalareanum, travelflags)
        })
        .unwrap_or(0)
    }

    pub fn aas_enable_routing_area(&mut self, areanum: i32, enable: bool) -> bool {
        self.with_router(|router| router.enable_routing_area(areanum, Some(enable)))
            .unwrap_or(false)
    }

    pub fn aas_swimming(&self, host: &mut dyn BotHost, origin: Vec3) -> bool {
        let mut testorg = origin;
        testorg[2] -= 2.0;
        host.point_contents(testorg)
            & (movement::CONTENTS_LAVA | movement::CONTENTS_SLIME | movement::CONTENTS_WATER)
            != 0
    }

    #[allow(clippy::too_many_arguments)]
    pub fn aas_predict_route(
        &mut self,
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
    ) -> Option<(goal::PredictRoute, bool)> {
        self.with_router(|router| {
            goal::predict_route(
                router,
                areanum,
                origin,
                goalareanum,
                travelflags,
                maxareas,
                maxtime,
                stopevent,
                stopcontents,
                stoptfl,
                stopareanum,
            )
        })
    }

    pub fn aas_predict_client_movement(
        &mut self,
        host: &mut dyn BotHost,
        params: &PredictParams,
    ) -> Option<ClientMove> {
        let world = self.world_adapter(host);
        let phys = self.phys_settings();
        movement::predict_client_movement(&world, &phys, params)
    }

    /// `AAS_AlternativeRouteGoals` (`be_aas_routealt.c`).
    #[allow(clippy::too_many_arguments)]
    pub fn aas_alternative_route_goals(
        &mut self,
        start: Vec3,
        startareanum: i32,
        goal_origin: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxaltroutegoals: i32,
        ty: i32,
    ) -> Vec<AltRouteGoal> {
        const ALTROUTEGOAL_ALL: i32 = 1;
        const ALTROUTEGOAL_CLUSTERPORTALS: i32 = 2;
        const ALTROUTEGOAL_VIEWPORTALS: i32 = 4;
        if startareanum == 0 || goalareanum == 0 || maxaltroutegoals <= 0 {
            return Vec::new();
        }
        let Some(aas) = self.aas.clone() else {
            return Vec::new();
        };
        let goaltraveltime = self.aas_area_travel_time_to_goal_area(
            startareanum,
            Some(start),
            goalareanum,
            travelflags,
        );
        let numareas = aas.areas.len();
        // (valid, starttime, goaltime) per area.
        let mut midrange: Vec<Option<(i32, i32)>> = vec![None; numareas];
        #[allow(clippy::needless_range_loop)]
        for i in 1..numareas {
            if ty & ALTROUTEGOAL_ALL == 0 {
                let contents = aas.settings(i as i32).map_or(0, |s| s.contents);
                let cluster = ty & ALTROUTEGOAL_CLUSTERPORTALS != 0
                    && contents & crate::aas::AREACONTENTS_CLUSTERPORTAL != 0;
                let view = ty & ALTROUTEGOAL_VIEWPORTALS != 0
                    && contents & crate::aas::AREACONTENTS_VIEWPORTAL != 0;
                if !cluster && !view {
                    continue;
                }
            }
            if !goal::area_reachability(&aas, i as i32) {
                continue;
            }
            let starttime = self.aas_area_travel_time_to_goal_area(
                startareanum,
                Some(start),
                i as i32,
                travelflags,
            );
            if starttime == 0 || starttime as f32 > 1.1 * goaltraveltime as f32 {
                continue;
            }
            let goaltime =
                self.aas_area_travel_time_to_goal_area(i as i32, None, goalareanum, travelflags);
            if goaltime == 0 || goaltime as f32 > 0.8 * goaltraveltime as f32 {
                continue;
            }
            let _ = goal_origin;
            midrange[i] = Some((starttime, goaltime));
        }
        let mut out = Vec::new();
        for i in 1..numareas {
            if midrange[i].is_none() {
                continue;
            }
            // Flood the connected midrange cluster through faces.
            let mut cluster = Vec::new();
            let mut stack = vec![i as i32];
            while let Some(areanum) = stack.pop() {
                if midrange[areanum as usize].is_none() && !cluster.contains(&areanum) {
                    continue;
                }
                if cluster.contains(&areanum) {
                    continue;
                }
                cluster.push(areanum);
                for (_facenum, face) in aas.area_faces(areanum) {
                    let other = if face.frontarea == areanum {
                        face.backarea
                    } else {
                        face.frontarea
                    };
                    if other != 0
                        && (other as usize) < numareas
                        && midrange[other as usize].is_some()
                        && !cluster.contains(&other)
                    {
                        stack.push(other);
                    }
                }
            }
            for &areanum in &cluster {
                // Keep times for the chosen area; mark flooded by
                // clearing after selection below.
                let _ = areanum;
            }
            let mut mid = [0.0f32; 3];
            for &areanum in &cluster {
                if let Some(center) = aas.area_center(areanum) {
                    for axis in 0..3 {
                        mid[axis] += center[axis];
                    }
                }
            }
            if !cluster.is_empty() {
                for component in mid.iter_mut() {
                    *component /= cluster.len() as f32;
                }
            }
            let mut bestareanum = 0;
            let mut bestdist = 999999.0f32;
            for &areanum in &cluster {
                if let Some(center) = aas.area_center(areanum) {
                    let dir = [mid[0] - center[0], mid[1] - center[1], mid[2] - center[2]];
                    let dist = crate::aas::length(dir);
                    if dist < bestdist {
                        bestdist = dist;
                        bestareanum = areanum;
                    }
                }
            }
            if bestareanum != 0 {
                let (starttime, goaltime) = midrange[bestareanum as usize].unwrap_or((0, 0));
                let center = aas.area_center(bestareanum).unwrap_or([0.0; 3]);
                out.push(AltRouteGoal {
                    origin: center,
                    areanum: bestareanum,
                    starttraveltime: starttime as u16,
                    goaltraveltime: goaltime as u16,
                    extratraveltime: (starttime + goaltime - goaltraveltime) as u16,
                });
            }
            for &areanum in &cluster {
                midrange[areanum as usize] = None;
            }
            if out.len() >= maxaltroutegoals as usize {
                break;
            }
        }
        out
    }

    // ---- elementary actions (be_ea.c) ----

    fn ea_mut(&mut self, client: i32) -> Option<&mut ElementaryActions> {
        if client < 0 || client > MAX_CLIENTS as i32 {
            return None;
        }
        self.ea.get_mut(client as usize)
    }

    pub fn ea_say(&mut self, host: &mut dyn BotHost, client: i32, text: &str) {
        if let Some(ea) = self.ea_mut(client) {
            let command = ea.say(text);
            host.client_command(client, &command.0);
        }
    }

    pub fn ea_say_team(&mut self, host: &mut dyn BotHost, client: i32, text: &str) {
        if let Some(ea) = self.ea_mut(client) {
            let command = ea.say_team(text);
            host.client_command(client, &command.0);
        }
    }

    pub fn ea_command(&mut self, host: &mut dyn BotHost, client: i32, text: &str) {
        if let Some(ea) = self.ea_mut(client) {
            let command = ea.command(text);
            host.client_command(client, &command.0);
        }
    }

    pub fn ea_action(&mut self, client: i32, action: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.action(action);
        }
    }

    pub fn ea_gesture(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.gesture();
        }
    }

    pub fn ea_talk(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.talk();
        }
    }

    pub fn ea_attack(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.attack();
        }
    }

    pub fn ea_use(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.use_();
        }
    }

    pub fn ea_respawn(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.respawn();
        }
    }

    pub fn ea_crouch(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.crouch();
        }
    }

    pub fn ea_move_up(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_up();
        }
    }

    pub fn ea_move_down(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_down();
        }
    }

    pub fn ea_move_forward(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_forward();
        }
    }

    pub fn ea_move_back(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_back();
        }
    }

    pub fn ea_move_left(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_left();
        }
    }

    pub fn ea_move_right(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_right();
        }
    }

    pub fn ea_select_weapon(&mut self, client: i32, weapon: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.select_weapon(weapon);
        }
    }

    pub fn ea_jump(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.jump();
        }
    }

    pub fn ea_delayed_jump(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.delayed_jump();
        }
    }

    pub fn ea_move(&mut self, client: i32, dir: Vec3, speed: f32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.move_(dir, speed);
        }
    }

    pub fn ea_view(&mut self, client: i32, viewangles: Vec3) {
        if let Some(ea) = self.ea_mut(client) {
            ea.view(viewangles);
        }
    }

    pub fn ea_end_regular(&mut self, client: i32, thinktime: f32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.end_regular(thinktime);
        }
    }

    pub fn ea_get_input(&mut self, client: i32, thinktime: f32) -> BotInput {
        self.ea_mut(client)
            .map_or_else(BotInput::default, |ea| ea.get_input(thinktime))
    }

    pub fn ea_reset_input(&mut self, client: i32) {
        if let Some(ea) = self.ea_mut(client) {
            ea.reset_input();
        }
    }

    // ---- character (be_ai_char.c) ----

    pub fn load_character(&mut self, host: &mut dyn BotHost, filename: &str, skill: f32) -> i32 {
        let reload = self.reload_characters();
        let mut loader = BotFilesLoader { host };
        self.characters
            .load_character(&mut loader, filename, skill, reload)
    }

    pub fn free_character(&mut self, handle: i32) {
        let reload = self.reload_characters();
        self.characters.free(handle, reload);
    }

    pub fn characteristic_float(&self, handle: i32, index: i32) -> f32 {
        self.characters
            .get(handle)
            .map_or(0.0, |character| character.float(index))
    }

    pub fn characteristic_bfloat(&self, handle: i32, index: i32, min: f32, max: f32) -> f32 {
        self.characters
            .get(handle)
            .map_or(0.0, |character| character.bounded_float(index, min, max))
    }

    pub fn characteristic_integer(&self, handle: i32, index: i32) -> i32 {
        self.characters
            .get(handle)
            .map_or(0, |character| character.integer(index))
    }

    pub fn characteristic_binteger(&self, handle: i32, index: i32, min: i32, max: i32) -> i32 {
        self.characters
            .get(handle)
            .map_or(0, |character| character.bounded_integer(index, min, max))
    }

    pub fn characteristic_string(&self, handle: i32, index: i32) -> Option<&str> {
        self.characters.get(handle)?.string(index)
    }

    // ---- chat (be_ai_chat.c) ----

    pub fn alloc_chat_state(&mut self) -> i32 {
        for (handle, slot) in self.chat_states.iter_mut().enumerate().skip(1) {
            if slot.is_none() {
                *slot = Some(ChatState::new());
                return handle as i32;
            }
        }
        0
    }

    fn chat_state_mut(&mut self, handle: i32) -> Option<&mut ChatState> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.chat_states[handle as usize].as_mut()
    }

    pub fn free_chat_state(&mut self, handle: i32) {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return;
        }
        if let Some(mut state) = self.chat_states[handle as usize].take() {
            self.chat.free_chat_state(&mut state);
        }
    }

    pub fn queue_console_message(&mut self, handle: i32, ty: i32, message: &str) {
        let time = self.time;
        // Split borrows: chat data and the state table.
        let BotLibInstance {
            chat, chat_states, ..
        } = self;
        if handle > 0
            && handle <= MAX_CLIENTS as i32
            && let Some(state) = chat_states[handle as usize].as_mut()
        {
            chat.queue_console_message(state, ty, message, time);
        }
    }

    pub fn remove_console_message(&mut self, handle: i32, message_handle: i32) {
        let BotLibInstance {
            chat, chat_states, ..
        } = self;
        if handle > 0
            && handle <= MAX_CLIENTS as i32
            && let Some(state) = chat_states[handle as usize].as_mut()
        {
            chat.remove_console_message(state, message_handle);
        }
    }

    pub fn next_console_message(&self, handle: i32) -> Option<ConsoleMessage> {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return None;
        }
        self.chat_states[handle as usize]
            .as_ref()?
            .next_console_message()
            .cloned()
    }

    pub fn num_console_messages(&self, handle: i32) -> i32 {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return 0;
        }
        self.chat_states[handle as usize]
            .as_ref()
            .map_or(0, |state| state.num_console_messages() as i32)
    }

    pub fn initial_chat(&mut self, handle: i32, ty: &str, mcontext: i32, vars: &[Option<&str>; 8]) {
        let time = self.time;
        let BotLibInstance {
            chat,
            chat_states,
            rng,
            ..
        } = self;
        if handle > 0
            && handle <= MAX_CLIENTS as i32
            && let Some(state) = chat_states[handle as usize].as_mut()
        {
            chat.initial_chat(state, ty, mcontext as u32, vars, time, rng);
        }
    }

    pub fn num_initial_chats(&self, handle: i32, ty: &str) -> i32 {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return 0;
        }
        self.chat_states[handle as usize]
            .as_ref()
            .map_or(0, |state| state.num_initial_chats(ty) as i32)
    }

    pub fn reply_chat(
        &mut self,
        handle: i32,
        message: &str,
        mcontext: i32,
        vcontext: i32,
        vars: &[Option<&str>; 8],
    ) -> bool {
        let time = self.time;
        let BotLibInstance {
            chat,
            chat_states,
            rng,
            ..
        } = self;
        if handle > 0
            && handle <= MAX_CLIENTS as i32
            && let Some(state) = chat_states[handle as usize].as_mut()
        {
            chat.reply_chat(
                state,
                message,
                mcontext as u32,
                vcontext as u32,
                vars,
                time,
                rng,
            )
        } else {
            false
        }
    }

    pub fn chat_length(&self, handle: i32) -> i32 {
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return 0;
        }
        self.chat_states[handle as usize]
            .as_ref()
            .map_or(0, |state| state.chat_length() as i32)
    }

    pub fn enter_chat(&mut self, host: &mut dyn BotHost, handle: i32, clientto: i32, sendto: i32) {
        let command = self
            .chat_state_mut(handle)
            .and_then(|state| state.enter_chat(clientto, sendto));
        if let Some(command) = command {
            // C sends through BotClientCommand with the chat
            // state's client.
            let client = self
                .chat_states
                .get(handle as usize)
                .and_then(|state| state.as_ref())
                .map_or(0, |state| state.client());
            host.client_command(client, &command.0);
        }
    }

    pub fn get_chat_message(&mut self, handle: i32, size: i32) -> String {
        self.chat_state_mut(handle)
            .map_or_else(String::new, |state| state.get_chat_message(size))
    }

    pub fn string_contains(&self, haystack: &str, needle: &str, case_sensitive: bool) -> i32 {
        crate::chat::string_contains(haystack, needle, case_sensitive)
    }

    pub fn find_match(&self, string: &str, context: i32) -> Option<BotMatch> {
        self.chat.find_match(string, context as u32)
    }

    pub fn unify_white_spaces(&self, string: &str) -> String {
        crate::chat::unify_white_spaces(string)
    }

    pub fn replace_synonyms(&mut self, string: &str, context: i32) -> String {
        let mut out = string.to_string();
        self.chat
            .replace_weighted_synonyms(&mut out, context as u32, &mut self.rng);
        out
    }

    pub fn load_chat_file(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        chatfile: &str,
        chatname: &str,
    ) -> i32 {
        let BotLibInstance {
            chat,
            chat_states,
            libvars,
            ..
        } = self;
        if handle <= 0 || handle > MAX_CLIENTS as i32 {
            return BLERR_CANNOTLOADICHAT;
        }
        let Some(state) = chat_states[handle as usize].as_mut() else {
            return BLERR_CANNOTLOADICHAT;
        };
        let mut loader = BotFilesLoader { host };
        if chat.load_chat_file(state, &mut loader, libvars, chatfile, chatname) {
            BLERR_NOERROR
        } else {
            BLERR_CANNOTLOADICHAT
        }
    }

    pub fn set_chat_gender(&mut self, handle: i32, gender: i32) {
        if let Some(state) = self.chat_state_mut(handle) {
            state.set_gender(gender);
        }
    }

    pub fn set_chat_name(&mut self, handle: i32, name: &str, client: i32) {
        if let Some(state) = self.chat_state_mut(handle) {
            state.set_name(name, client);
        }
    }

    // ---- goal (be_ai_goal.c) ----

    pub fn alloc_goal_state(&mut self, client: i32) -> i32 {
        self.goal.alloc_state(client)
    }

    pub fn free_goal_state(&mut self, handle: i32) {
        self.goal.free_state(handle);
    }

    pub fn reset_goal_state(&mut self, handle: i32) {
        self.goal.reset_state(handle);
    }

    pub fn reset_avoid_goals(&mut self, handle: i32) {
        self.goal.reset_avoid_goals(handle);
    }

    pub fn remove_from_avoid_goals(&mut self, handle: i32, number: i32) {
        let time = self.time;
        self.goal.remove_from_avoid_goals(handle, number, time);
    }

    pub fn push_goal(&mut self, handle: i32, goal: Goal) {
        self.goal.push_goal(handle, goal);
    }

    pub fn pop_goal(&mut self, handle: i32) {
        self.goal.pop_goal(handle);
    }

    pub fn empty_goal_stack(&mut self, handle: i32) {
        self.goal.empty_goal_stack(handle);
    }

    pub fn dump_avoid_goals(&self, handle: i32) -> Vec<String> {
        self.goal.dump_avoid_goals(handle, self.time)
    }

    pub fn dump_goal_stack(&self, handle: i32) -> Vec<String> {
        self.goal.dump_goal_stack(handle)
    }

    pub fn goal_name(&self, number: i32) -> String {
        self.goal.goal_name(number)
    }

    pub fn get_top_goal(&self, handle: i32) -> Option<Goal> {
        self.goal.top_goal(handle)
    }

    pub fn get_second_goal(&self, handle: i32) -> Option<Goal> {
        self.goal.second_goal(handle)
    }

    pub fn choose_ltg_item(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
    ) -> bool {
        self.refresh_dropped_weight();
        let BotLibInstance {
            aas,
            router_state,
            goal,
            time,
            ..
        } = self;
        let (Some(aas), Some(state)) = (aas.as_deref(), router_state.take()) else {
            return false;
        };
        let mut adapter = GoalAdapter {
            aas,
            router: Router::with_state(aas, state),
            host: RefCell::new(host),
            time: *time,
        };
        let out = goal.choose_ltg_item(handle, &mut adapter, origin, inventory, travelflags);
        *router_state = Some(adapter.router.into_state());
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub fn choose_nbg_item(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        origin: Vec3,
        inventory: &[i32],
        travelflags: i32,
        ltg: Option<Goal>,
        maxtime: f32,
    ) -> bool {
        self.refresh_dropped_weight();
        let BotLibInstance {
            aas,
            router_state,
            goal,
            time,
            ..
        } = self;
        let (Some(aas), Some(state)) = (aas.as_deref(), router_state.take()) else {
            return false;
        };
        let mut adapter = GoalAdapter {
            aas,
            router: Router::with_state(aas, state),
            host: RefCell::new(host),
            time: *time,
        };
        let out = goal.choose_nbg_item(
            handle,
            &mut adapter,
            origin,
            inventory,
            travelflags,
            ltg,
            maxtime,
        );
        *router_state = Some(adapter.router.into_state());
        out
    }

    fn refresh_dropped_weight(&mut self) {
        if let Some(var) = self.libvars.get("droppedweight") {
            let value = var.value;
            self.goal.set_dropped_weight(value);
        }
    }

    pub fn touching_goal(&self, origin: Vec3, goal: &Goal) -> bool {
        goal::touching_goal(origin, goal)
    }

    pub fn item_goal_in_vis_but_not_visible(
        &mut self,
        host: &mut dyn BotHost,
        viewer: i32,
        eye: Vec3,
        goal: &Goal,
    ) -> bool {
        let ltime = if goal.entitynum > 0 {
            self.entities
                .get(goal.entitynum as usize)
                .map(|entity| entity.ltime)
        } else {
            None
        };
        let BotLibInstance {
            aas,
            router_state,
            time,
            ..
        } = self;
        let (Some(aas), Some(state)) = (aas.as_deref(), router_state.take()) else {
            return false;
        };
        let adapter = GoalAdapter {
            aas,
            router: Router::with_state(aas, state),
            host: RefCell::new(host),
            time: *time,
        };
        let out = goal::item_goal_in_vis_but_not_visible(&adapter, viewer, eye, goal, ltime);
        *router_state = Some(adapter.router.into_state());
        out
    }

    pub fn get_level_item_goal(&self, index: i32, name: &str) -> Option<(i32, Goal)> {
        self.goal.level_item_goal(index, name)
    }

    pub fn get_next_camp_spot_goal(&self, num: i32) -> Option<(i32, Goal)> {
        self.goal.next_camp_spot_goal(num)
    }

    pub fn get_map_location_goal(&self, name: &str) -> Option<Goal> {
        self.goal.map_location_goal(name)
    }

    pub fn avoid_goal_time(&self, handle: i32, number: i32) -> f32 {
        self.goal.avoid_goal_time(handle, number, self.time)
    }

    pub fn set_avoid_goal_time(&mut self, handle: i32, number: i32, avoidtime: f32) {
        let time = self.time;
        self.goal
            .set_avoid_goal_time(handle, number, avoidtime, time);
    }

    pub fn init_level_items(&mut self, host: &mut dyn BotHost) {
        // BotInitLevelItems runs at load_map before routing state
        // exists; build a throwaway router for its area queries.
        let Some(aas) = self.aas.as_deref() else {
            return;
        };
        let state = self
            .router_state
            .take()
            .unwrap_or_else(|| RouterState::new(aas));
        let router = Router::with_state(aas, state);
        let adapter = GoalAdapter {
            aas,
            router,
            host: RefCell::new(host),
            time: self.time,
        };
        let entities = self.bsp_entities.clone();
        let mut goal = core::mem::take(&mut self.goal);
        goal.init_level_items(&adapter, &entities, &mut self.libvars);
        self.goal = goal;
        self.router_state = Some(adapter.router.into_state());
    }

    pub fn update_entity_items(&mut self, host: &mut dyn BotHost) {
        let snapshots: Vec<EntitySnapshot> = self
            .entities
            .iter()
            .enumerate()
            .filter(|(_, entity)| entity.valid)
            .map(|(num, entity)| EntitySnapshot {
                num: num as i32,
                ty: entity.ty,
                modelindex: entity.modelindex,
                origin: entity.origin,
                lastvisorigin: entity.lastvisorigin,
                ltime: entity.ltime,
            })
            .collect();
        let BotLibInstance {
            aas,
            router_state,
            goal,
            time,
            ..
        } = self;
        let (Some(aas), Some(state)) = (aas.as_deref(), router_state.take()) else {
            return;
        };
        let adapter = GoalAdapter {
            aas,
            router: Router::with_state(aas, state),
            host: RefCell::new(host),
            time: *time,
        };
        goal.update_entity_items(&adapter, &snapshots);
        *router_state = Some(adapter.router.into_state());
    }

    pub fn load_item_weights(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        filename: &str,
    ) -> i32 {
        let mut loader = BotFilesLoader { host };
        self.goal.load_item_weights(handle, &mut loader, filename)
    }

    pub fn free_item_weights(&mut self, handle: i32) {
        self.goal.free_item_weights(handle);
    }

    pub fn interbreed_goal_fuzzy_logic(&mut self, parent1: i32, parent2: i32, child: i32) {
        self.goal.interbreed_fuzzy(parent1, parent2, child);
    }

    pub fn save_goal_fuzzy_logic(&mut self, handle: i32, filename: &str) {
        self.goal.save_fuzzy(handle, filename);
    }

    pub fn mutate_goal_fuzzy_logic(&mut self, handle: i32, range: f32) {
        let BotLibInstance { goal, rng, .. } = self;
        let mut random = || rng.random();
        goal.mutate_fuzzy(handle, range, &mut random);
    }

    pub fn genetic_parents_and_child_selection(
        &mut self,
        numranks: i32,
        ranks: &[f32],
    ) -> Option<(i32, i32, i32)> {
        let n = (numranks.max(0) as usize).min(ranks.len());
        genetic::parents_and_child(&mut self.rng, &ranks[..n])
            .map(|(p1, p2, child)| (p1 as i32, p2 as i32, child as i32))
    }

    // ---- move (be_ai_move.c) ----

    pub fn alloc_move_state(&mut self) -> i32 {
        self.move_states.alloc()
    }

    pub fn free_move_state(&mut self, handle: i32) {
        self.move_states.free(handle);
    }

    pub fn reset_move_state(&mut self, handle: i32) {
        if let Some(state) = self.move_states.get_mut(handle) {
            state.reset();
        }
    }

    pub fn init_move_state(&mut self, handle: i32, initmove: &InitMove) {
        if let Some(state) = self.move_states.get_mut(handle) {
            state.init(initmove);
        }
    }

    pub fn reset_avoid_reach(&mut self, handle: i32) {
        if let Some(state) = self.move_states.get_mut(handle) {
            state.reset_avoid_reach();
        }
    }

    pub fn reset_last_avoid_reach(&mut self, handle: i32) {
        if let Some(state) = self.move_states.get_mut(handle) {
            state.reset_last_avoid_reach();
        }
    }

    pub fn add_avoid_spot(&mut self, handle: i32, origin: Vec3, radius: f32, spot_type: i32) {
        if let Some(state) = self.move_states.get_mut(handle) {
            state.add_avoid_spot(origin, radius, spot_type);
        }
    }

    fn world_adapter<'a>(&'a self, host: &'a mut dyn BotHost) -> WorldAdapter<'a> {
        WorldAdapter {
            aas: self.aas.as_deref(),
            entities: &self.entities,
            bsp_entities: &self.bsp_entities,
            host: RefCell::new(host),
        }
    }

    fn set_brush_model_types(&mut self, host: &mut dyn BotHost) {
        let Some(aas) = self.aas.as_deref() else {
            return;
        };
        let state = self
            .router_state
            .take()
            .unwrap_or_else(|| RouterState::new(aas));
        let mut router = Router::with_state(aas, state);
        let world = self.world_adapter(host);
        let mut rng = BotRng::new(0);
        let mut move_ai = MoveAi::new(&world, aas, &mut router, || rng.random());
        move_ai.set_brush_model_types();
        self.modeltypes = move_ai.modeltypes;
        self.router_state = Some(router.into_state());
    }

    /// Run one movement operation with a fresh `MoveAi` context
    /// over the instance state; grapple commands drain to the
    /// host for the move state's client.
    fn with_move_ai<R>(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        f: impl FnOnce(
            &mut MoveAi<WorldAdapter, &mut dyn FnMut() -> f32>,
            &mut crate::move_ai::MoveState,
            &mut ElementaryActions,
        ) -> R,
    ) -> Option<R> {
        let aas = self.aas.as_deref()?;
        let state = self.router_state.take()?;
        let mut router = Router::with_state(aas, state);
        let world = WorldAdapter {
            aas: Some(aas),
            entities: &self.entities,
            bsp_entities: &self.bsp_entities,
            host: RefCell::new(host),
        };
        let phys = self.phys_settings();
        let libvars = self.move_libvars();
        let time = self.time;
        let modeltypes = self.modeltypes;
        // Split borrows across disjoint fields.
        let BotLibInstance {
            move_states,
            ea,
            rng,
            ..
        } = self;
        let ms = move_states.get_mut(handle)?;
        let client = ms.client;
        let ea = ea
            .get_mut(client.clamp(0, MAX_CLIENTS as i32) as usize)
            .unwrap();
        let mut random = || rng.random();
        let mut move_ai = MoveAi::new(
            &world,
            aas,
            &mut router,
            &mut random as &mut dyn FnMut() -> f32,
        );
        move_ai.phys = phys;
        move_ai.libvars = libvars;
        move_ai.now = time;
        move_ai.modeltypes = modeltypes;
        let out = f(&mut move_ai, ms, ea);
        let commands = core::mem::take(&mut move_ai.commands);
        self.modeltypes = move_ai.modeltypes;
        drop(move_ai);
        self.router_state = Some(router.into_state());
        for command in commands {
            world.host.borrow_mut().client_command(client, &command.0);
        }
        Some(out)
    }

    pub fn move_to_goal(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        goal: Option<&Goal>,
        travelflags: i32,
    ) -> MoveResult {
        let move_goal = goal.map(|goal| MoveGoal {
            origin: goal.origin,
            areanum: goal.areanum,
            entitynum: goal.entitynum,
        });
        let mut result = MoveResult::default();
        let out = self.with_move_ai(host, handle, |move_ai, ms, ea| {
            let mut result = MoveResult::default();
            move_ai.move_to_goal(ms, ea, move_goal.as_ref(), travelflags, &mut result);
            result
        });
        if let Some(out) = out {
            result = out;
        } else {
            result.failure = true;
        }
        result
    }

    pub fn move_in_direction(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        dir: Vec3,
        speed: f32,
        move_type: i32,
    ) -> bool {
        self.with_move_ai(host, handle, |move_ai, ms, ea| {
            move_ai.move_in_direction(ms, ea, dir, speed, move_type)
        })
        .unwrap_or(false)
    }

    pub fn reachability_area(&mut self, host: &mut dyn BotHost, origin: Vec3, client: i32) -> i32 {
        // BotReachabilityArea needs no move state; run it over a
        // scratch context.
        let Some(aas) = self.aas.as_deref() else {
            return 0;
        };
        let Some(state) = self.router_state.take() else {
            return goal::fuzzy_point_reachability_area(aas, origin);
        };
        let mut router = Router::with_state(aas, state);
        let world = self.world_adapter(host);
        let mut rng = BotRng::new(0);
        let move_ai = MoveAi::new(&world, aas, &mut router, || rng.random());
        let out = move_ai.reachability_area(origin, client);
        drop(move_ai);
        self.router_state = Some(router.into_state());
        out
    }

    pub fn movement_view_target(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        goal: Option<&Goal>,
        travelflags: i32,
        lookahead: f32,
    ) -> Option<Vec3> {
        let move_goal = goal.map(|goal| MoveGoal {
            origin: goal.origin,
            areanum: goal.areanum,
            entitynum: goal.entitynum,
        });
        self.with_move_ai(host, handle, |move_ai, ms, _ea| {
            move_ai.movement_view_target(ms, move_goal.as_ref(), travelflags, lookahead)
        })
        .flatten()
    }

    pub fn predict_visible_position(
        &mut self,
        host: &mut dyn BotHost,
        origin: Vec3,
        areanum: i32,
        goal: Option<&Goal>,
        travelflags: i32,
    ) -> Option<Vec3> {
        let move_goal = goal.map(|goal| MoveGoal {
            origin: goal.origin,
            areanum: goal.areanum,
            entitynum: goal.entitynum,
        });
        let aas = self.aas.as_deref()?;
        let state = self.router_state.take()?;
        let mut router = Router::with_state(aas, state);
        let world = WorldAdapter {
            aas: Some(aas),
            entities: &self.entities,
            bsp_entities: &self.bsp_entities,
            host: RefCell::new(host),
        };
        let BotLibInstance { rng, .. } = self;
        let mut random = || rng.random();
        let mut move_ai = MoveAi::new(&world, aas, &mut router, &mut random);
        move_ai.now = self.time;
        let out =
            move_ai.predict_visible_position(origin, areanum, move_goal.as_ref(), travelflags);
        drop(move_ai);
        self.router_state = Some(router.into_state());
        out
    }

    // ---- weapon (be_ai_weap.c) ----

    pub fn alloc_weapon_state(&mut self) -> i32 {
        self.weapon.alloc_state()
    }

    pub fn free_weapon_state(&mut self, handle: i32) {
        self.weapon.free_state(handle);
    }

    pub fn reset_weapon_state(&mut self, handle: i32) {
        self.weapon.reset_state(handle);
    }

    pub fn load_weapon_weights(
        &mut self,
        host: &mut dyn BotHost,
        handle: i32,
        filename: &str,
    ) -> i32 {
        let reload = self.reload_characters();
        let mut loader = BotFilesLoader { host };
        self.weapon
            .load_weapon_weights(handle, &mut loader, filename, reload)
    }

    pub fn choose_best_fight_weapon(&self, handle: i32, inventory: &[i32]) -> i32 {
        self.weapon.choose_best_fight_weapon(handle, inventory)
    }

    pub fn get_weapon_info(&self, handle: i32, weapon: i32) -> Option<WeaponInfo> {
        self.weapon.weapon_info(handle, weapon).cloned()
    }
}

// ---- world adapters ----

/// [`MovementWorld`] + [`MoveWorld`] over the instance's AAS,
/// entity projection, BSP entities, and host. The host sits in a
/// `RefCell` because movement queries take `&self` while host
/// traces take `&mut`.
struct WorldAdapter<'a> {
    aas: Option<&'a Aas>,
    entities: &'a [EntityInfo],
    bsp_entities: &'a [BspEntity],
    host: RefCell<&'a mut dyn BotHost>,
}

impl WorldAdapter<'_> {
    fn entity(&self, entnum: i32) -> Option<&EntityInfo> {
        if entnum < 0 {
            return None;
        }
        self.entities.get(entnum as usize)
    }
}

impl MovementWorld for WorldAdapter<'_> {
    fn trace_client_bbox(
        &self,
        start: Vec3,
        end: Vec3,
        presencetype: i32,
        passent: i32,
    ) -> AasTrace {
        let Some(aas) = self.aas else {
            return AasTrace {
                fraction: 1.0,
                endpos: end,
                ..AasTrace::default()
            };
        };
        let trace = aas.trace_client_bbox(start, end, presencetype);
        let mut out = AasTrace {
            startsolid: trace.startsolid,
            fraction: trace.fraction,
            endpos: trace.endpos,
            ent: trace.ent,
            lastarea: trace.lastarea,
            area: trace.area,
            planenum: trace.planenum,
        };
        // Entity collision half of AAS_TraceClientBBox: sweep the
        // presence box against solid entities through the host.
        let (mins, maxs) = movement::presence_type_bounding_box(presencetype);
        let mut host = self.host.borrow_mut();
        for (num, entity) in self.entities.iter().enumerate() {
            let num = num as i32;
            if !entity.valid || num == passent || num == ENTITYNUM_WORLD {
                continue;
            }
            if entity.solid != SOLID_BBOX && entity.solid != SOLID_BSP {
                continue;
            }
            let hit = host.entity_trace(
                start,
                Some(mins),
                Some(maxs),
                end,
                num,
                movement::CONTENTS_SOLID,
            );
            if hit.fraction < out.fraction {
                out.fraction = hit.fraction;
                out.endpos = hit.end_pos;
                out.ent = num;
                out.startsolid = hit.start_solid;
            }
        }
        out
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
        let hit = self
            .host
            .borrow_mut()
            .trace(start, mins, maxs, end, passent, contents);
        BspTrace {
            startsolid: hit.start_solid,
            fraction: hit.fraction,
            endpos: hit.end_pos,
        }
    }

    fn point_contents(&self, point: Vec3) -> i32 {
        self.host.borrow_mut().point_contents(point)
    }

    fn point_area_num(&self, point: Vec3) -> i32 {
        self.aas.map_or(0, |aas| aas.point_area(point))
    }

    fn area_contents(&self, areanum: i32) -> i32 {
        self.aas
            .and_then(|aas| aas.area_contents(areanum))
            .unwrap_or(0)
    }

    fn area_flags(&self, areanum: i32) -> i32 {
        self.aas
            .and_then(|aas| aas.area_flags(areanum))
            .unwrap_or(0)
    }

    fn area_presence_type(&self, areanum: i32) -> i32 {
        self.aas.map_or(0, |aas| aas.area_presence_type(areanum))
    }

    fn plane_normal(&self, planenum: i32) -> Vec3 {
        self.aas
            .and_then(|aas| aas.plane(planenum))
            .map_or([0.0; 3], |plane| plane.normal)
    }

    fn trace_areas(&self, start: Vec3, end: Vec3, maxareas: i32) -> Vec<(i32, Vec3)> {
        self.aas.map_or_else(Vec::new, |aas| {
            aas.trace_areas(start, end, maxareas.max(0) as usize)
        })
    }

    fn ladder_faces(&self, areanum: i32, origin: Vec3) -> Vec<LadderFace> {
        let Some(aas) = self.aas else {
            return Vec::new();
        };
        aas.area_face_index(areanum)
            .iter()
            .filter_map(|&signed| {
                let face = aas.face(signed.abs())?;
                let side = usize::from(signed < 0);
                let plane = aas.plane(face.planenum ^ side as i32)?;
                Some(LadderFace {
                    faceflags: face.faceflags,
                    plane_normal: plane.normal,
                    plane_dist: plane.dist,
                    origin_inside: aas.point_inside_face(signed.abs(), origin, 0.1),
                })
            })
            .collect()
    }

    fn point_presence_type(&self, point: Vec3) -> i32 {
        self.aas.map_or(crate::aas::PRESENCE_NONE, |aas| {
            aas.point_presence_type(point)
        })
    }
}

impl MoveWorld for WorldAdapter<'_> {
    fn trace_bsp_ent(
        &self,
        start: Vec3,
        mins: Option<Vec3>,
        maxs: Option<Vec3>,
        end: Vec3,
        passent: i32,
        contents: i32,
    ) -> EntTrace {
        let hit = self
            .host
            .borrow_mut()
            .trace(start, mins, maxs, end, passent, contents);
        EntTrace {
            startsolid: hit.start_solid,
            allsolid: hit.all_solid,
            fraction: hit.fraction,
            endpos: hit.end_pos,
            ent: hit.entity,
        }
    }

    fn entity_modelindex(&self, entnum: i32) -> i32 {
        self.entity(entnum).map_or(0, |entity| entity.modelindex)
    }

    fn entity_model_num(&self, entnum: i32) -> i32 {
        // AAS_EntityModelNum: modelindex of a SOLID_BSP entity.
        self.entity(entnum)
            .filter(|entity| entity.solid == SOLID_BSP)
            .map_or(0, |entity| entity.modelindex)
    }

    fn next_entity(&self, entnum: i32) -> i32 {
        // AAS_NextEntity: next valid entity, 0 when done.
        let start = (entnum + 1).max(0) as usize;
        for (num, entity) in self.entities.iter().enumerate().skip(start) {
            if entity.valid {
                return num as i32;
            }
        }
        0
    }

    fn entity_type(&self, entnum: i32) -> i32 {
        self.entity(entnum).map_or(0, |entity| entity.ty)
    }

    fn entity_weapon(&self, entnum: i32) -> i32 {
        self.entity(entnum).map_or(0, |entity| entity.weapon)
    }

    fn bsp_model_mins_maxs_origin(&self, modelnum: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        self.host.borrow_mut().model_bounds(modelnum, angles)
    }

    fn origin_of_mover_with_model_num(&self, modelnum: i32) -> Option<Vec3> {
        self.entities
            .iter()
            .find(|entity| entity.valid && entity.modelindex == modelnum && modelnum != 0)
            .map(|entity| entity.origin)
    }

    fn next_bsp_entity(&self, ent: i32) -> i32 {
        let next = ent + 1;
        if next >= 1 && (next as usize) < self.bsp_entities.len() {
            next
        } else {
            0
        }
    }

    fn bsp_epair(&self, ent: i32, key: &str) -> Option<String> {
        if ent <= 0 {
            return None;
        }
        self.bsp_entities
            .get(ent as usize)?
            .pairs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }
}

/// [`GoalWorld`] over the same state plus the router.
struct GoalAdapter<'a> {
    aas: &'a Aas,
    router: Router<'a>,
    host: RefCell<&'a mut dyn BotHost>,
    time: f32,
}

impl GoalWorld for GoalAdapter<'_> {
    fn time(&self) -> f32 {
        self.time
    }

    fn reachability_area(&mut self, origin: Vec3, _client: i32) -> i32 {
        goal::fuzzy_point_reachability_area(self.aas, origin)
    }

    fn area_reachability(&self, areanum: i32) -> bool {
        goal::area_reachability(self.aas, areanum)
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
        self.aas.point_area(point)
    }

    fn point_contents(&self, point: Vec3) -> i32 {
        self.host.borrow_mut().point_contents(point)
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
        let hit = self
            .host
            .borrow_mut()
            .trace(start, mins, maxs, end, passent, contents);
        BspTrace {
            startsolid: hit.start_solid,
            fraction: hit.fraction,
            endpos: hit.end_pos,
        }
    }

    fn drop_to_floor(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> Option<Vec3> {
        let mut end = origin;
        end[2] -= 100.0;
        let trace = self.trace_bsp(
            origin,
            Some(mins),
            Some(maxs),
            end,
            0,
            movement::CONTENTS_SOLID,
        );
        if trace.startsolid {
            None
        } else {
            Some(trace.endpos)
        }
    }

    fn best_reachable_area(&self, origin: Vec3, mins: Vec3, maxs: Vec3) -> (i32, Vec3) {
        goal::best_reachable_area(self.aas, origin, mins, maxs)
    }

    fn area_jumppad(&self, areanum: i32) -> bool {
        self.aas
            .settings(areanum)
            .is_some_and(|s| s.contents & crate::aas::AREACONTENTS_JUMPPAD != 0)
    }
}

/// Parse the BSP entity string (`AAS_ParseBSPEntities`): entities
/// are `{ "key" "value" ... }` blocks; index 0 is the unused
/// dummy C keeps, so `AAS_NextBSPEntity(0)` answers 1.
pub fn parse_bsp_entities(data: &[u8]) -> Vec<BspEntity> {
    let text = String::from_utf8_lossy(data);
    let mut entities = vec![BspEntity::default()];
    let mut chars = text.chars().peekable();
    loop {
        // Skip to the next '{'.
        let mut found = false;
        for c in chars.by_ref() {
            if c == '{' {
                found = true;
                break;
            }
        }
        if !found {
            break;
        }
        let mut entity = BspEntity::default();
        loop {
            // Next quoted string or closing brace.
            let mut token = None;
            for c in chars.by_ref() {
                if c == '}' {
                    break;
                }
                if c == '"' {
                    let mut value = String::new();
                    for c in chars.by_ref() {
                        if c == '"' {
                            break;
                        }
                        value.push(c);
                    }
                    token = Some(value);
                    break;
                }
            }
            let Some(key) = token else {
                break;
            };
            // The value is the next quoted string.
            let mut value = String::new();
            let mut in_value = false;
            for c in chars.by_ref() {
                if c == '"' {
                    if in_value {
                        break;
                    }
                    in_value = true;
                } else if in_value {
                    value.push(c);
                }
            }
            entity.pairs.push((key, value));
        }
        entities.push(entity);
    }
    entities
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::collections::BTreeMap;

    #[derive(Default)]
    struct FakeHost {
        files: BTreeMap<String, Vec<u8>>,
        commands: Vec<(i32, String)>,
    }

    impl FileLoader for FakeHost {
        fn load(&mut self, filename: &str) -> Option<Vec<u8>> {
            self.files.get(filename).cloned()
        }
    }

    impl BotHost for FakeHost {
        fn trace(
            &mut self,
            _start: Vec3,
            _mins: Option<Vec3>,
            _maxs: Option<Vec3>,
            end: Vec3,
            _pass: i32,
            _mask: i32,
        ) -> HostTrace {
            HostTrace {
                fraction: 1.0,
                end_pos: end,
                entity: ENTITYNUM_NONE,
                ..HostTrace::default()
            }
        }
        fn entity_trace(
            &mut self,
            start: Vec3,
            mins: Option<Vec3>,
            maxs: Option<Vec3>,
            end: Vec3,
            pass: i32,
            mask: i32,
        ) -> HostTrace {
            self.trace(start, mins, maxs, end, pass, mask)
        }
        fn point_contents(&mut self, _point: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _p1: Vec3, _p2: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> Vec<u8> {
            b"{ \"classname\" \"worldspawn\" } { \"classname\" \"info_camp\" \"origin\" \"1 2 3\" }"
                .to_vec()
        }
        fn model_bounds(&mut self, _model: i32, _angles: Vec3) -> (Vec3, Vec3, Vec3) {
            ([0.0; 3], [0.0; 3], [0.0; 3])
        }
        fn client_command(&mut self, client: i32, command: &str) {
            self.commands.push((client, command.to_string()));
        }
    }

    #[test]
    fn lifecycle_and_libvars() {
        let mut instance = BotLibInstance::default();
        let mut host = FakeHost::default();
        assert_eq!(instance.start_frame(1.0), BLERR_LIBRARYNOTSETUP);
        // No botfiles: weapon/goal setup fails like C.
        assert_ne!(instance.setup(&mut host), BLERR_NOERROR);
        assert!(!instance.is_setup());
        instance.libvar_set("sv_mapChecksum", "42");
        assert_eq!(instance.libvar_get("sv_mapChecksum"), "42");
        assert_eq!(instance.libvar_get("unset"), "");
        assert_eq!(instance.load_map(&mut host, None), BLERR_LIBRARYNOTSETUP);
    }

    #[test]
    fn bsp_entities_parse_with_dummy_zero() {
        let entities = parse_bsp_entities(
            b"{ \"classname\" \"worldspawn\" \"message\" \"hi\" }\n{ \"classname\" \"item_health\" \"origin\" \"10 20 30\" }",
        );
        assert_eq!(entities.len(), 3);
        assert_eq!(entities[1].value("classname"), Some("worldspawn"));
        assert_eq!(entities[2].vector("origin"), Some([10.0, 20.0, 30.0]));
    }

    #[test]
    fn ea_and_chat_states_are_per_instance() {
        let mut a = BotLibInstance::default();
        let mut b = BotLibInstance::default();
        let mut host = FakeHost::default();
        a.ea_attack(3);
        a.ea_view(3, [10.0, 20.0, 0.0]);
        let input = a.ea_get_input(3, 0.05);
        assert_ne!(input.actionflags, 0);
        assert_eq!(b.ea_get_input(3, 0.05).actionflags, 0);
        a.ea_say(&mut host, 3, "hello");
        assert_eq!(host.commands, vec![(3, "say hello".to_string())]);
        let chat = a.alloc_chat_state();
        assert_eq!(chat, 1);
        a.set_chat_name(chat, "sarge", 3);
        a.queue_console_message(chat, 0, "hi there");
        assert_eq!(a.num_console_messages(chat), 1);
        assert_eq!(b.num_console_messages(chat), 0);
        a.free_chat_state(chat);
        assert_eq!(a.num_console_messages(chat), 0);
    }
}
