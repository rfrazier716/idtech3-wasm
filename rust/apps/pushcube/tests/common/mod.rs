//! A real server under a native game, without the rest of the
//! engine: `server::Server` linking, `trace`, `trace_hits`, and
//! point contents over a `collision::Space`, behind the typed
//! `GameHost` the product's server host implements. The range
//! scenario tests and the frame-cost bench drive the range game
//! through it, so shots and movement meet the real S2 engine
//! paths, not a recording double.
//!
//! The map is brushless by default (the `zero_alloc` map: one
//! split, two empty leaves, world +-4096). Set `RANGE_BSP` to a
//! compiled `range.bsp` (`examples/target-range/build-assets.py`)
//! to run against the real walls.
#![allow(dead_code)]

use std::collections::{BTreeMap, VecDeque};

use collision::{Bounds as Extents, Rules, Scratch, Space, Sweep, Vec3 as CVec3};
use game_api::sdk_types::{CvarValue, HostStep};
use game_api::{
    GameAnswer, GameCall, GameHost, GameStep, HitList, ModuleFault, Seat, Trace, TraceQuery,
    UserCmd, Vec3, WorldEntities,
};
use server::{Bounds, Collision, Found, Server};

fn trig(angle: f64) -> (f64, f64) {
    (angle.sin(), angle.cos())
}

/// The brushless map from `server/tests/zero_alloc.rs`.
pub fn empty_map_bytes() -> Vec<u8> {
    let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
    lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();
    lumps[1].extend_from_slice(&[0u8; 64]);
    lumps[1].extend_from_slice(&0_i32.to_le_bytes());
    lumps[1].extend_from_slice(&1_i32.to_le_bytes());
    for f in [1.0_f32, 0.0, 0.0, 0.0] {
        lumps[2].extend_from_slice(&f.to_le_bytes());
    }
    for v in [0_i32, -1, -2] {
        lumps[3].extend_from_slice(&v.to_le_bytes());
    }
    lumps[3].extend_from_slice(&[0u8; 24]);
    for (cluster, area) in [(0_i32, 0_i32), (1, 1)] {
        lumps[4].extend_from_slice(&cluster.to_le_bytes());
        lumps[4].extend_from_slice(&area.to_le_bytes());
        lumps[4].extend_from_slice(&[0u8; 40]);
    }
    for f in [-4096.0_f32, -4096.0, -4096.0, 4096.0, 4096.0, 4096.0] {
        lumps[7].extend_from_slice(&f.to_le_bytes());
    }
    lumps[7].extend_from_slice(&[0u8; 16]);
    let mut out = Vec::new();
    out.extend_from_slice(b"IBSP");
    out.extend_from_slice(&46_i32.to_le_bytes());
    let mut offset = 8 + 17 * 8;
    for lump in &lumps {
        out.extend_from_slice(&(offset as i32).to_le_bytes());
        out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
        offset += lump.len();
    }
    for lump in &lumps {
        out.extend_from_slice(lump);
    }
    out
}

/// The map the host loads: `RANGE_BSP` if set, else brushless.
pub fn map_bytes() -> Vec<u8> {
    match std::env::var_os("RANGE_BSP") {
        Some(path) => std::fs::read(&path)
            .unwrap_or_else(|e| panic!("RANGE_BSP {}: {e}", path.to_string_lossy())),
        None => empty_map_bytes(),
    }
}

pub struct ServerHost {
    pub space: Space,
    pub scratch: Scratch,
    pub server: Server,
    found: Found,
    /// Entity string tokens `Init` parses.
    pub tokens: VecDeque<String>,
    /// Arguments of the client command being dispatched.
    pub argv: Vec<String>,
    /// Queued user commands per seat; `user_cmd` pops one.
    pub cmds: BTreeMap<u32, VecDeque<UserCmd>>,
    /// Reliable commands sent, with their seat.
    pub server_commands: Vec<(Option<u32>, String)>,
    pub configstrings: BTreeMap<usize, String>,
    pub prints: Vec<String>,
    pub millis: i32,
}

impl ServerHost {
    pub fn new() -> Self {
        Self::with_map(&map_bytes())
    }

    pub fn with_map(bsp: &[u8]) -> Self {
        let mut space = Space::default();
        let mut scratch = Scratch::default();
        space.load(bsp, &mut scratch).expect("map loads");
        let mut server = Server::new();
        server.resize(0, 1024);
        server.clear_world(&space).expect("world model");
        Self {
            space,
            scratch,
            server,
            found: Found::default(),
            tokens: VecDeque::new(),
            argv: Vec::new(),
            cmds: BTreeMap::new(),
            server_commands: Vec::new(),
            configstrings: BTreeMap::new(),
            prints: Vec::new(),
            millis: 0,
        }
    }

    /// Entity string for `Init`: worldspawn plus the given
    /// `{ key value ... }` blocks.
    pub fn set_entities(&mut self, entities: &[&[(&str, &str)]]) {
        self.tokens.clear();
        let mut push = |s: &str| self.tokens.push_back(s.to_string());
        push("{");
        push("classname");
        push("worldspawn");
        push("}");
        for entity in entities {
            push("{");
            for (k, v) in *entity {
                push(k);
                push(v);
            }
            push("}");
        }
    }

    fn collision(&mut self) -> (Collision<'_>, &mut Found, &Server) {
        (
            Collision {
                space: &mut self.space,
                scratch: &mut self.scratch,
                rules: Rules::default(),
                trig: &trig,
            },
            &mut self.found,
            &self.server,
        )
    }
}

impl game_api::LegacyBotlib for ServerHost {}

impl GameHost for ServerHost {
    fn print(&mut self, message: &str) {
        self.prints.push(message.to_string());
    }
    fn milliseconds(&mut self) -> i32 {
        self.millis
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> CvarValue {
        CvarValue {
            value: default.parse().unwrap_or(0.0),
            integer: default.parse().unwrap_or(0),
            string: default.to_string(),
        }
    }
    fn cvar_update(&mut self, _name: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn configstring(&mut self, index: usize) -> String {
        self.configstrings.get(&index).cloned().unwrap_or_default()
    }
    fn set_configstring(&mut self, index: usize, value: &str) {
        self.configstrings.insert(index, value.to_string());
    }
    fn userinfo(&mut self, _seat: Seat) -> String {
        String::new()
    }
    fn set_userinfo(&mut self, _seat: Seat, _value: &str) {}
    fn send_console_command(&mut self, _command: &str) {}
    fn send_server_command(
        &mut self,
        seat: Option<Seat>,
        command: &str,
    ) -> Result<GameStep, ModuleFault> {
        self.server_commands
            .push((seat.map(Seat::get), command.to_string()));
        Ok(HostStep::Done(()))
    }
    fn drop_client(&mut self, _seat: Seat, _reason: &str) -> Result<GameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        self.server.link_entity(world, &self.space, number);
    }
    fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        self.server.unlink_entity(world, number);
    }
    fn entities_in_box(
        &mut self,
        world: &dyn WorldEntities,
        mins: Vec3,
        maxs: Vec3,
        list: &mut [i32],
    ) -> usize {
        let mut found = Found::default();
        self.server
            .area_entities(world, &Bounds { mins, maxs }, list.len(), &mut found);
        for (slot, n) in list.iter_mut().zip(found.numbers.iter()) {
            *slot = i32::from(*n);
        }
        found.numbers.len()
    }
    fn trace(
        &mut self,
        world: &dyn WorldEntities,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        pass_entity: i32,
        content_mask: i32,
    ) -> Trace {
        let sweep = Sweep {
            start: CVec3(start),
            end: CVec3(end),
            bounds: Extents {
                mins: CVec3(mins),
                maxs: CVec3(maxs),
            },
            mask: content_mask,
            capsule: false,
        };
        let (mut collision, found, server) = self.collision();
        let probe = server
            .trace_with_box(world, &mut collision, sweep, pass_entity, found)
            .expect("trace");
        let t = probe.value.trace;
        Trace {
            fraction: t.fraction,
            end: t.end_pos.0,
            plane_normal: t.plane.normal.0,
            plane_dist: t.plane.dist,
            surface_flags: t.surface_flags,
            contents: t.contents,
            entity: t.entity_num,
            all_solid: t.all_solid,
            start_solid: t.start_solid,
            hit_box: probe.value.hit_box,
        }
    }
    fn trace_hits(&mut self, world: &dyn WorldEntities, query: &TraceQuery, out: &mut HitList) {
        let (mut collision, found, server) = self.collision();
        server
            .trace_hits(world, &mut collision, query, found, out)
            .expect("trace_hits");
    }
    fn point_contents(&mut self, world: &dyn WorldEntities, point: Vec3, pass_entity: i32) -> i32 {
        let (mut collision, found, server) = self.collision();
        server
            .point_contents(world, &mut collision, CVec3(point), pass_entity, found)
            .expect("point_contents")
            .value
    }
    fn in_pvs(&mut self, _eye: Vec3, _target: Vec3) -> bool {
        true
    }
    fn set_brush_model(&mut self, _world: &mut dyn WorldEntities, _number: usize, name: &str) {
        panic!("the range has no brush entities ({name})");
    }
    fn user_cmd(&mut self, seat: Seat) -> Option<UserCmd> {
        self.cmds.get_mut(&seat.get())?.pop_front()
    }
    fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        self.argv.clone()
    }
    fn entity_token(&mut self) -> Option<String> {
        self.tokens.pop_front()
    }
    fn resume(&mut self, _call: GameCall, _answer: GameAnswer) -> Result<GameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
}
