//! Direct-drive parity for the native push-cube modules.
//!
//! Composition constructs registered modules but does not
//! drive them through the frame loop yet (issue #102), so
//! this suite drives the modules directly against
//! recording hosts that replicate the QVM check sinks in
//! `guest/check/runner`: same entity tokens, room boxes,
//! brush bounds, snapshot sequence, and usercmds. The game
//! transcript and final origins are the QVM push-cube
//! check's (`guest/check/check.py`); the cgame scene
//! submission shape is the QVM cgame sink's. Where the
//! typed boundary collapses QVM traps into one call
//! (map load), the log says so instead of faking two.

use std::collections::BTreeMap;

use cgame_api::{
    CgameAnswer, CgameCall, CgameHost, CgameModule, CgameStep, CvarValue as CgameCvar, FontHandle,
    ModelHandle, ModuleFault, RefEntity, SceneView, ShaderHandle, SkinHandle, SnapshotView,
    SoundHandle, Trace as CgameTrace, UserCmd as CgameUserCmd, Vec3 as CgameVec3,
};
use game_api::{
    CvarValue, EntityState, GameAnswer, GameCall, GameHost, GameModule, GameStep, HostStep,
    ModuleFault as GameFault, PlayerState, Seat, Trace, UserCmd, Vec3, WorldEntities,
};
use pushcube_app::{composition_config, module_spec, template_module_spec};
use sdk_types::{Word, entity_state, player_state};
use ui_api::{UiAnswer, UiCall, UiHost, UiModule};

// ------------------------------------------------------------ game host

const ENTITYNUM_WORLD: i32 = 1022;

struct RecordingGameHost {
    tokens: Vec<&'static str>,
    next_token: usize,
    cmd_time: i32,
    configstrings: BTreeMap<usize, String>,
    log: Vec<String>,
}

impl RecordingGameHost {
    fn new() -> Self {
        Self {
            tokens: vec![
                "{",
                "classname",
                "worldspawn",
                "}",
                "{",
                "classname",
                "light",
                "origin",
                "0 0 200",
                "light",
                "300",
                "}",
                "{",
                "classname",
                "func_pushcube",
                "origin",
                "0 0 32",
                "targetname",
                "pushcube",
                "model",
                "*1",
                "}",
                "{",
                "classname",
                "info_player_deathmatch",
                "origin",
                "-160 0 24",
                "angle",
                "0",
                "}",
            ],
            next_token: 0,
            cmd_time: 1000,
            configstrings: BTreeMap::new(),
            log: Vec::new(),
        }
    }

    fn boxes(&self, world: &dyn WorldEntities, pass: i32, mask: i32) -> Vec<(i32, Vec3, Vec3)> {
        let mut out = vec![
            (
                ENTITYNUM_WORLD,
                [-272.0, -272.0, -16.0],
                [272.0, 272.0, 0.0],
            ),
            (
                ENTITYNUM_WORLD,
                [-272.0, -272.0, 256.0],
                [272.0, 272.0, 272.0],
            ),
            (
                ENTITYNUM_WORLD,
                [256.0, -272.0, -16.0],
                [272.0, 272.0, 272.0],
            ),
            (
                ENTITYNUM_WORLD,
                [-272.0, -272.0, -16.0],
                [-256.0, 272.0, 272.0],
            ),
            (
                ENTITYNUM_WORLD,
                [-272.0, 256.0, -16.0],
                [272.0, 272.0, 272.0],
            ),
            (
                ENTITYNUM_WORLD,
                [-272.0, -272.0, -16.0],
                [272.0, -256.0, 272.0],
            ),
        ];
        for idx in 0..world.count() {
            if idx as i32 == pass {
                continue;
            }
            let ent = world.entity(idx);
            if !ent.linked || ent.contents == 0 || ent.contents & mask == 0 {
                continue;
            }
            out.push((
                idx as i32,
                [
                    ent.origin[0] + ent.mins[0],
                    ent.origin[1] + ent.mins[1],
                    ent.origin[2] + ent.mins[2],
                ],
                [
                    ent.origin[0] + ent.maxs[0],
                    ent.origin[1] + ent.maxs[1],
                    ent.origin[2] + ent.maxs[2],
                ],
            ));
        }
        out
    }
}

impl game_api::LegacyBotlib for RecordingGameHost {}

impl GameHost for RecordingGameHost {
    fn print(&mut self, message: &str) {
        self.log.push(format!("trap_Print {message:?}"));
    }
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> CvarValue {
        CvarValue {
            string: default.to_string(),
            ..CvarValue::default()
        }
    }
    fn cvar_update(&mut self, _name: &str) -> CvarValue {
        CvarValue::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn cvar_value(&mut self, name: &str) -> CvarValue {
        if name == "sv_maxclients" {
            CvarValue {
                value: 8.0,
                integer: 8,
                string: "8".to_string(),
            }
        } else {
            CvarValue::default()
        }
    }
    fn configstring(&mut self, index: usize) -> String {
        self.configstrings.get(&index).cloned().unwrap_or_default()
    }
    fn set_configstring(&mut self, index: usize, value: &str) {
        self.log
            .push(format!("trap_SetConfigstring {index} {value:?}"));
        self.configstrings.insert(index, value.to_string());
    }
    fn userinfo(&mut self, _seat: Seat) -> String {
        String::new()
    }
    fn set_userinfo(&mut self, _seat: Seat, _value: &str) {}
    fn send_console_command(&mut self, _command: &str) {}
    fn send_server_command(
        &mut self,
        _seat: Option<Seat>,
        _command: &str,
    ) -> Result<GameStep, GameFault> {
        Ok(HostStep::Done(()))
    }
    fn drop_client(&mut self, _seat: Seat, _reason: &str) -> Result<GameStep, GameFault> {
        Ok(HostStep::Done(()))
    }
    fn link_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        let ent = world.entity(number);
        world.set_abs_box(
            number,
            [
                ent.origin[0] + ent.mins[0],
                ent.origin[1] + ent.mins[1],
                ent.origin[2] + ent.mins[2],
            ],
            [
                ent.origin[0] + ent.maxs[0],
                ent.origin[1] + ent.maxs[1],
                ent.origin[2] + ent.maxs[2],
            ],
        );
        world.set_linked(number, true);
        world.bump_linkcount(number);
    }
    fn unlink_entity(&mut self, world: &mut dyn WorldEntities, number: usize) {
        world.set_linked(number, false);
    }
    fn entities_in_box(
        &mut self,
        _world: &dyn WorldEntities,
        _mins: Vec3,
        _maxs: Vec3,
        _list: &mut [i32],
    ) -> usize {
        0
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
        let mut best = Trace {
            end,
            entity: ENTITYNUM_WORLD,
            contents: 1,
            ..Trace::default()
        };
        for (entity, bmin, bmax) in self.boxes(world, pass_entity, content_mask) {
            let lo = [bmin[0] - maxs[0], bmin[1] - maxs[1], bmin[2] - maxs[2]];
            let hi = [bmax[0] - mins[0], bmax[1] - mins[1], bmax[2] - mins[2]];
            if (0..3).all(|i| start[i] > lo[i] && start[i] < hi[i]) {
                best.fraction = 0.0;
                best.start_solid = true;
                best.all_solid = true;
                best.entity = entity;
                continue;
            }
            let mut tmin = f32::NEG_INFINITY;
            let mut tmax = 1.0f32;
            let mut axis = usize::MAX;
            let mut sign = 0.0f32;
            let mut hit = true;
            for i in 0..3 {
                let d = end[i] - start[i];
                if d.abs() < 1e-9 {
                    if start[i] < lo[i] || start[i] > hi[i] {
                        hit = false;
                        break;
                    }
                } else {
                    let inv = 1.0 / d;
                    let mut t0 = (lo[i] - start[i]) * inv;
                    let mut t1 = (hi[i] - start[i]) * inv;
                    let mut s = -1.0f32;
                    if t0 > t1 {
                        std::mem::swap(&mut t0, &mut t1);
                        s = 1.0;
                    }
                    if t0 >= tmin {
                        tmin = t0;
                        axis = i;
                        sign = s;
                    }
                    tmax = tmax.min(t1);
                    if tmin > tmax {
                        hit = false;
                        break;
                    }
                }
            }
            if hit && axis != usize::MAX && tmin >= 0.0 && tmin < best.fraction {
                best.fraction = tmin;
                best.entity = entity;
                best.plane_normal = [0.0; 3];
                best.plane_normal[axis] = sign;
                best.end = [
                    start[0] + tmin * (end[0] - start[0]),
                    start[1] + tmin * (end[1] - start[1]),
                    start[2] + tmin * (end[2] - start[2]),
                ];
            }
        }
        if best.start_solid {
            best.fraction = 0.0;
            best.end = start;
        }
        best
    }
    fn trace_hits(
        &mut self,
        _world: &dyn WorldEntities,
        _query: &sdk_types::TraceQuery,
        out: &mut sdk_types::HitList,
    ) {
        // Push-cube never asks for a hit list; an empty answer
        // keeps the recorded transcript unchanged.
        self.log.push("trace_hits".to_string());
        out.clear();
    }
    fn point_contents(&mut self, _world: &dyn WorldEntities, _point: Vec3, _pass: i32) -> i32 {
        0
    }
    fn in_pvs(&mut self, _eye: Vec3, _target: Vec3) -> bool {
        true
    }
    fn set_brush_model(&mut self, world: &mut dyn WorldEntities, number: usize, name: &str) {
        self.log.push(format!("trap_SetBrushModel {name:?}"));
        let index: i32 = name.trim_start_matches('*').parse().unwrap_or(0);
        world.set_modelindex(number, index);
        world.set_bmodel(number, true);
        world.set_bounds(number, [-33.0; 3], [33.0; 3]);
        world.set_contents(number, -1);
        world.set_linked(number, true);
    }
    fn user_cmd(&mut self, _seat: Seat) -> Option<UserCmd> {
        self.cmd_time += 50;
        Some(UserCmd {
            server_time: self.cmd_time,
            forward: 127,
            ..UserCmd::default()
        })
    }
    fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn entity_token(&mut self) -> Option<String> {
        let token = self.tokens.get(self.next_token)?;
        self.next_token += 1;
        Some(token.to_string())
    }
    fn resume(&mut self, _call: GameCall, _answer: GameAnswer) -> Result<GameStep, GameFault> {
        Ok(HostStep::Done(()))
    }
}

fn drive_game(thinks: i32) -> (Vec<String>, Vec3, Vec3, PlayerState, Vec<EntityState>) {
    let mut game = pushcube_game::PushcubeGame::new();
    let mut host = RecordingGameHost::new();
    game.dispatch(
        &mut host,
        GameCall::Init {
            level_time_ms: 1000,
            random_seed: 42,
            restart: false,
        },
    )
    .unwrap();
    let answer = game
        .dispatch(
            &mut host,
            GameCall::ClientConnect {
                seat: Seat::new(0),
                first_time: true,
                is_bot: false,
            },
        )
        .unwrap();
    assert_eq!(
        answer,
        GameAnswer::ClientConnect {
            allow: true,
            deny_reason: String::new()
        }
    );
    game.dispatch(&mut host, GameCall::ClientBegin { seat: Seat::new(0) })
        .unwrap();
    let mut level_time = 1000;
    for _ in 0..thinks {
        game.dispatch(&mut host, GameCall::ClientThink { seat: Seat::new(0) })
            .unwrap();
        level_time += 50;
        game.dispatch(
            &mut host,
            GameCall::RunFrame {
                level_time_ms: level_time,
            },
        )
        .unwrap();
    }
    let mut player_origin = [0.0; 3];
    let mut cube_origin = [0.0; 3];
    let mut ps = [Word::default(); 117];
    let mut entities = Vec::new();
    game.with_world_entities(&mut |world| {
        ps = world.player_state(0);
        player_origin = player_state::origin(&ps);
        cube_origin = entity_state::origin(&world.entity(64).state);
        entities = (0..world.count())
            .map(|i| world.entity(i))
            .filter(|ent| ent.linked && matches!(entity_state::e_type(&ent.state), 1 | 4))
            .map(|ent| ent.state)
            .collect();
    });
    (host.log, player_origin, cube_origin, ps, entities)
}

#[test]
fn game_transcript_and_origins_match_qvm_check() {
    let (log, player, cube, _, _) = drive_game(200);
    let expected: Vec<String> = [
        "trap_SetBrushModel \"*1\"",
        "trap_Print \"pushcube: cube entity 64 model *1 bounds (-33 -33 -33)..(33 33 33)\\n\"",
        "trap_SetConfigstring 20 \"pushcube-1\"",
        "trap_SetConfigstring 21 \"1000\"",
        "trap_SetConfigstring 3 \"\"",
        "trap_SetConfigstring 33 \"*1\"",
        "trap_Print \"pushcube: game initialized\\n\"",
        "trap_Print \"pushcube: client 0 spawned at -160 0 33\\n\"",
    ]
    .iter()
    .map(|line| line.to_string())
    .collect();
    assert_eq!(log, expected);
    // The QVM check's final origins (guest/check/check.py):
    // player 176.500 0.000 24.000, cube 224.500 0.000 0.000.
    for (got, want) in player.iter().zip([176.5, 0.0, 24.0]) {
        assert!((got - want).abs() < 0.001, "player origin {player:?}");
    }
    for (got, want) in cube.iter().zip([224.5, 0.0, 0.0]) {
        assert!((got - want).abs() < 0.001, "cube origin {cube:?}");
    }
}

#[test]
fn game_drive_is_deterministic() {
    let first = drive_game(200);
    let second = drive_game(200);
    assert_eq!(first.0, second.0);
    assert_eq!(first.1.map(f32::to_bits), second.1.map(f32::to_bits));
    assert_eq!(first.2.map(f32::to_bits), second.2.map(f32::to_bits));
}

// ------------------------------------------------------------ cgame host

struct RecordingCgameHost {
    snapshot_num: i32,
    snapshot_time: i32,
    cmd_num: i32,
    models: BTreeMap<String, i32>,
    shaders: BTreeMap<String, i32>,
    log: Vec<String>,
    snap_ps: PlayerState,
    snap_entities: Vec<EntityState>,
    snap_areamask: [u8; 32],
    snap_time: i32,
    snap_seq: i32,
    snap_valid: bool,
}

impl RecordingCgameHost {
    fn new() -> Self {
        Self {
            snapshot_num: 0,
            snapshot_time: 0,
            cmd_num: 0,
            models: BTreeMap::new(),
            shaders: BTreeMap::new(),
            log: Vec::new(),
            snap_ps: [Word::default(); 117],
            snap_entities: Vec::new(),
            snap_areamask: [0; 32],
            snap_time: 0,
            snap_seq: 0,
            snap_valid: true,
        }
    }

    fn handle(&mut self, table_is_models: bool, base: i32, name: &str) -> i32 {
        let table = if table_is_models {
            &mut self.models
        } else {
            &mut self.shaders
        };
        let next = base + table.len() as i32;
        *table.entry(name.to_string()).or_insert(next)
    }

    /// The QVM cgame sink's deterministic snapshot: own
    /// player runs +x, cube slides slower, another player
    /// at yaw 45, one ignored entity.
    fn fill_snapshot(&mut self, num: i32) {
        let k = num - 2;
        self.snap_time = 950 + 50 * k;
        self.snap_areamask = core::array::from_fn(|i| i as u8);
        self.snap_seq = 11 + k;
        self.snap_ps = [Word::default(); 117];
        player_state::set_origin(&mut self.snap_ps, [-160.0 + 8.0 * k as f32, 0.0, 24.0]);
        player_state::set_velocity(&mut self.snap_ps, [160.0, 0.0, 0.0]);
        player_state::set_viewangles(&mut self.snap_ps, [0.0; 3]);
        player_state::set_viewheight(&mut self.snap_ps, 26);
        let entities: [(i32, i32, Vec3, Vec3, i32); 4] = [
            (0, 1, [-160.0 + 8.0 * k as f32, 0.0, 24.0], [0.0; 3], 0),
            (64, 4, [4.0 * k as f32, 0.0, 0.0], [0.0; 3], 1),
            (1, 1, [0.0, 64.0, 24.0], [0.0, 45.0, 0.0], 0),
            (65, 0, [10.0, 10.0, 10.0], [0.0; 3], 0),
        ];
        self.snap_entities = entities
            .iter()
            .map(|(number, e_type, origin, angles, modelindex)| {
                let mut state = [Word::default(); 52];
                entity_state::set_number(&mut state, *number);
                entity_state::set_e_type(&mut state, *e_type);
                entity_state::set_origin(&mut state, *origin);
                entity_state::set_angles(&mut state, *angles);
                entity_state::set_modelindex(&mut state, *modelindex);
                state
            })
            .collect();
    }
}

impl cgame_api::LegacyCgame for RecordingCgameHost {}

impl CgameHost for RecordingCgameHost {
    fn print(&mut self, message: &str) {
        self.log.push(format!("trap_Print {message:?}"));
    }
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _name: &str, default: &str, _flags: u32) -> CgameCvar {
        CgameCvar {
            string: default.to_string(),
            ..CgameCvar::default()
        }
    }
    fn cvar_update(&mut self, _name: &str) -> CgameCvar {
        CgameCvar::default()
    }
    fn cvar_set(&mut self, _name: &str, _value: &str) {}
    fn send_console_command(&mut self, _command: &str) -> Result<CgameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn add_command(&mut self, _name: &str) {}
    fn send_client_command(&mut self, _command: &str) {}
    fn update_screen(&mut self) -> Result<CgameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn configstring(&mut self, index: usize) -> String {
        if index == 0 {
            "\\mapname\\pushcube\\g_gametype\\0".to_string()
        } else {
            String::new()
        }
    }
    fn current_snapshot_number(&mut self) -> (i32, i32) {
        self.log.push(format!(
            "trap_GetCurrentSnapshotNumber -> {} {}",
            self.snapshot_num, self.snapshot_time
        ));
        (self.snapshot_num, self.snapshot_time)
    }
    fn snapshot(&mut self, number: i32) -> Option<SnapshotView<'_>> {
        self.log.push(format!("trap_GetSnapshot {number}"));
        if number > 9000 || !self.snap_valid {
            return None;
        }
        if self.snap_entities.is_empty() || number != self.snapshot_num {
            self.fill_snapshot(number);
        }
        Some(SnapshotView {
            server_time_ms: self.snap_time,
            snap_flags: 0,
            areamask: self.snap_areamask,
            player_state: &self.snap_ps,
            entities: &self.snap_entities,
            server_command_sequence: self.snap_seq,
        })
    }
    fn server_command(&mut self, number: i32) -> Option<String> {
        self.log.push(format!("trap_GetServerCommand {number}"));
        Some(String::new())
    }
    fn current_cmd_number(&mut self) -> i32 {
        self.log
            .push(format!("trap_GetCurrentCmdNumber -> {}", self.cmd_num));
        self.cmd_num
    }
    fn user_cmd(&mut self, number: i32) -> Option<CgameUserCmd> {
        self.log.push(format!("trap_GetUserCmd {number}"));
        Some(CgameUserCmd {
            server_time: 1000 + 50 * (number - 1),
            angles: [0, 182 * (number - 1), 0],
            forward: 127,
            right: 32,
            ..CgameUserCmd::default()
        })
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn box_trace(
        &mut self,
        _start: CgameVec3,
        _mins: CgameVec3,
        _maxs: CgameVec3,
        end: CgameVec3,
        _model: ModelHandle,
        _mask: i32,
    ) -> CgameTrace {
        CgameTrace {
            end,
            ..CgameTrace::default()
        }
    }
    fn point_contents(&mut self, _point: CgameVec3, _model: ModelHandle) -> i32 {
        0
    }
    fn inline_model(&mut self, _index: i32) -> ModelHandle {
        ModelHandle::default()
    }
    fn num_inline_models(&mut self) -> i32 {
        0
    }
    fn mark_fragments(
        &mut self,
        _point: CgameVec3,
        _projection: CgameVec3,
        _radius: f32,
        _max: usize,
    ) -> Vec<CgameVec3> {
        Vec::new()
    }
    fn register_model(&mut self, name: &str) -> ModelHandle {
        let handle = self.handle(true, 100, name);
        self.log
            .push(format!("trap_R_RegisterModel {name:?} -> {handle}"));
        ModelHandle::from_raw(handle)
    }
    fn register_skin(&mut self, _name: &str) -> SkinHandle {
        SkinHandle::default()
    }
    fn register_shader(&mut self, name: &str) -> ShaderHandle {
        let handle = self.handle(false, 200, name);
        self.log
            .push(format!("trap_R_RegisterShader {name:?} -> {handle}"));
        ShaderHandle::from_raw(handle)
    }
    fn register_shader_no_mip(&mut self, name: &str) -> ShaderHandle {
        self.register_shader(name)
    }
    fn register_sound(&mut self, _name: &str) -> SoundHandle {
        SoundHandle::default()
    }
    fn register_font(&mut self, _name: &str, _point_size: i32) -> FontHandle {
        FontHandle::default()
    }
    fn clear_scene(&mut self) {
        self.log.push("trap_R_ClearScene".to_string());
    }
    fn add_ref_entity(&mut self, entity: &RefEntity) {
        self.log.push(format!(
            "trap_R_AddRefEntityToScene model={} origin={:?} frame={}",
            entity.model.raw(),
            entity.origin.map(f32::to_bits),
            entity.frame
        ));
    }
    fn add_poly(&mut self, _shader: ShaderHandle, _verts: &[(CgameVec3, [f32; 2], [u8; 4])]) {}
    fn add_light(&mut self, _origin: CgameVec3, _intensity: f32, _color: [f32; 3]) {}
    fn render_scene(&mut self, view: &SceneView) {
        self.log.push(format!(
            "trap_R_RenderScene origin={:?} fov={:?} time={} areamask={:?}",
            view.origin.map(f32::to_bits),
            view.fov.map(f32::to_bits),
            view.time_ms,
            &view.areamask[..4]
        ));
    }
    fn set_color(&mut self, color: Option<[f32; 4]>) {
        match color {
            None => self.log.push("trap_R_SetColor null".to_string()),
            Some(rgba) => self
                .log
                .push(format!("trap_R_SetColor {:?}", rgba.map(f32::to_bits))),
        }
    }
    fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        shader: ShaderHandle,
    ) {
        self.log.push(format!(
            "trap_R_DrawStretchPic {:?} shader={}",
            [x, y, w, h, s1, t1, s2, t2].map(f32::to_bits),
            shader.raw()
        ));
    }
    fn start_sound(
        &mut self,
        _origin: Option<CgameVec3>,
        _entity: i32,
        _channel: i32,
        _sound: SoundHandle,
    ) {
    }
    fn start_local_sound(&mut self, _sound: SoundHandle, _channel: i32) {}
    fn clear_looping_sounds(&mut self, _kill_all: bool) {}
    fn start_background_track(&mut self, _intro: &str, _loop_track: &str) {}
    fn stop_background_track(&mut self) {}
    fn read_file(&mut self, _name: &str) -> Option<Vec<u8>> {
        None
    }
    fn gl_config(&mut self) -> (i32, i32, f32) {
        self.log.push("trap_GetGlconfig 800x600".to_string());
        (800, 600, 800.0 / 600.0)
    }
    fn load_map(&mut self, name: &str) {
        // One typed call where the QVM sink logged
        // trap_CM_LoadMap and trap_R_LoadWorldMap.
        self.log.push(format!("trap_LoadMap {name:?}"));
    }
    fn lerp_tag(
        &mut self,
        model: ModelHandle,
        start_frame: i32,
        end_frame: i32,
        fraction: f32,
        tag: &str,
    ) -> Option<(CgameVec3, [CgameVec3; 3])> {
        self.log.push(format!(
            "trap_R_LerpTag mod={} start={} end={} frac={:08x} name={tag:?}",
            model.raw(),
            start_frame,
            end_frame,
            fraction.to_bits()
        ));
        Some((
            [1.0, 2.0, 3.0],
            [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        ))
    }
    fn resume(&mut self, _call: CgameCall, _answer: CgameAnswer) -> Result<CgameStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
}

fn drive_cgame(frames: i32) -> Vec<String> {
    let mut cgame = pushcube_cgame::PushcubeCgame::new();
    let mut host = RecordingCgameHost::new();
    cgame
        .dispatch(
            &mut host,
            CgameCall::Init {
                server_message_num: 1,
                last_executed_server_command: 10,
                client_num: 0,
            },
        )
        .unwrap();
    for k in 0..frames {
        host.snapshot_num = 2 + k;
        host.snapshot_time = 950 + 50 * k;
        host.cmd_num = k + 1;
        host.snap_entities.clear();
        cgame
            .dispatch(
                &mut host,
                CgameCall::DrawActiveFrame {
                    server_time_ms: 925 + 50 * k,
                    stereo: cgame_api::StereoFrame::Center,
                    demo_playing: false,
                },
            )
            .unwrap();
    }
    // Repeat frame: same snapshot, same command number.
    cgame
        .dispatch(
            &mut host,
            CgameCall::DrawActiveFrame {
                server_time_ms: 925 + 50 * (frames - 1),
                stereo: cgame_api::StereoFrame::Center,
                demo_playing: false,
            },
        )
        .unwrap();
    // Snapshot aged out: no scene this frame.
    host.snapshot_num = 9999;
    cgame
        .dispatch(
            &mut host,
            CgameCall::DrawActiveFrame {
                server_time_ms: 2000,
                stereo: cgame_api::StereoFrame::Center,
                demo_playing: false,
            },
        )
        .unwrap();
    assert_eq!(
        cgame
            .dispatch(&mut host, CgameCall::ConsoleCommand)
            .unwrap(),
        CgameAnswer::ConsoleCommand { handled: false }
    );
    assert_eq!(
        cgame
            .dispatch(&mut host, CgameCall::CrosshairPlayer)
            .unwrap(),
        CgameAnswer::CrosshairPlayer(-1)
    );
    assert_eq!(
        cgame.dispatch(&mut host, CgameCall::LastAttacker).unwrap(),
        CgameAnswer::LastAttacker(-1)
    );
    cgame.dispatch(&mut host, CgameCall::Shutdown).unwrap();
    host.log
}

#[test]
fn cgame_scene_submission_matches_qvm_sink_shape() {
    let log = drive_cgame(6);
    let count = |needle: &str| log.iter().filter(|line| line.starts_with(needle)).count();
    assert!(log.iter().any(|line| line
        == "trap_Print \"pushcube cgame: initialized for maps/pushcube.bsp, client 0\\n\""));
    assert_eq!(
        count("trap_LoadMap"),
        1,
        "typed map load collapses two traps"
    );
    assert!(
        log.iter()
            .any(|line| line == "trap_R_RegisterModel \"*1\" -> 100")
    );
    assert!(
        log.iter()
            .any(|line| line == "trap_R_RegisterModel \"models/players/sarge/lower.md3\" -> 101")
    );
    assert!(
        log.iter()
            .any(|line| line == "trap_R_RegisterShader \"gfx/2d/crosshaira\" -> 200")
    );
    assert!(
        log.iter()
            .any(|line| line == "trap_R_RegisterShader \"gfx/2d/bigchars\" -> 201")
    );
    // Six fresh frames plus the repeat frame draw; the
    // aged-out snapshot draws nothing.
    assert_eq!(count("trap_R_ClearScene"), 7);
    assert_eq!(count("trap_R_RenderScene"), 7);
    // Cube plus the other player's three parts per frame;
    // own body and the ignored entity never submit.
    assert_eq!(count("trap_R_AddRefEntityToScene"), 28);
    // Crosshair plus eleven HUD letters per frame.
    assert_eq!(count("trap_R_DrawStretchPic"), 84);
    // Server commands drain one per fresh snapshot.
    for seq in 11..=16 {
        assert!(
            log.iter()
                .any(|line| line == &format!("trap_GetServerCommand {seq}")),
            "missing server command {seq}"
        );
    }
    // The scene view carries the snapshot areamask and the
    // draw time the typed boundary used to drop.
    assert!(log.iter().any(
        |line| line.starts_with("trap_R_RenderScene") && line.contains("areamask=[0, 1, 2, 3]")
    ));
}

#[test]
fn cgame_drive_is_deterministic() {
    assert_eq!(drive_cgame(6), drive_cgame(6));
}

// ------------------------------------------------------------ separate hosts

#[test]
fn separate_hosts_exchange_only_serialized_snapshot() {
    // Game side: drive the native game in its host.
    let (_log, _player, cube, ps, entities) = drive_game(60);
    assert_eq!(entities.len(), 2, "player and cube in the snapshot set");

    // Serialize through the stock netcode delta format:
    // player state plus each entity, from zero baselines.
    let mut buffer = [0u8; 8192];
    let size = {
        let mut writer = netcode::Writer {
            data: &mut buffer,
            framing: netcode::Framing::Compressed,
            bit: 0,
            size: 0,
            overflowed: false,
        };
        netcode::player::write(&mut writer, &[Word::default(); 117], &ps);
        for state in &entities {
            let number = abi::EntityNum::new(entity_state::number(state), 1024).unwrap();
            netcode::entity::write(&mut writer, number, &[Word::default(); 52], state, true);
        }
        assert!(!writer.overflowed);
        writer.size
    };

    // Cgame side: a separate host decodes the datagram
    // into its snapshot store. Nothing else crosses.
    let mut reader = netcode::Reader {
        data: &buffer[..size],
        framing: netcode::Framing::Compressed,
        bit: 0,
        position: 0,
    };
    let mut decoded_ps = [Word::default(); 117];
    netcode::player::read(&mut reader, &mut decoded_ps).unwrap();
    assert_eq!(
        player_state::origin(&decoded_ps).map(f32::to_bits),
        player_state::origin(&ps).map(f32::to_bits)
    );
    let mut decoded_entities = Vec::new();
    for _ in &entities {
        let number = reader.take(10);
        let number = abi::EntityNum::new(number as i32, 1024).unwrap();
        let mut state = [Word::default(); 52];
        netcode::entity::read(&mut reader, number, &mut state).unwrap();
        decoded_entities.push(state);
    }
    let decoded_cube = decoded_entities
        .iter()
        .find(|state| entity_state::number(state) == 64)
        .expect("cube in decoded snapshot");
    assert_eq!(
        entity_state::origin(decoded_cube).map(f32::to_bits),
        cube.map(f32::to_bits)
    );

    // Feed the decoded snapshot to a native cgame in its
    // own host and draw: the cube submits at the decoded
    // origin, proving the cgame needed nothing but the
    // serialized snapshot.
    let mut cgame = pushcube_cgame::PushcubeCgame::new();
    let mut host = RecordingCgameHost::new();
    cgame
        .dispatch(
            &mut host,
            CgameCall::Init {
                server_message_num: 1,
                last_executed_server_command: 0,
                client_num: 0,
            },
        )
        .unwrap();
    host.snapshot_num = 2;
    host.snapshot_time = 4000;
    host.cmd_num = 1;
    host.snap_ps = decoded_ps;
    host.snap_entities = decoded_entities;
    host.snap_time = 4000;
    host.snap_seq = 0;
    host.snap_areamask = [0; 32];
    cgame
        .dispatch(
            &mut host,
            CgameCall::DrawActiveFrame {
                server_time_ms: 4000,
                stereo: cgame_api::StereoFrame::Center,
                demo_playing: false,
            },
        )
        .unwrap();
    let cube_bits = format!("{:?}", cube.map(f32::to_bits));
    assert!(
        host.log.iter().any(|line| {
            line.starts_with("trap_R_AddRefEntityToScene model=100") && line.contains(&cube_bits)
        }),
        "cube ref entity at decoded origin {cube:?}: {:?}",
        host.log
    );
}

// ------------------------------------------------------------ ui, template, wiring

struct RecordingUiHost {
    log: Vec<String>,
}

impl ui_api::LegacyUi for RecordingUiHost {}

impl UiHost for RecordingUiHost {
    fn print(&mut self, message: &str) {
        self.log.push(format!("trap_Print {message:?}"));
    }
    fn milliseconds(&mut self) -> i32 {
        0
    }
    fn cvar_register(&mut self, _n: &str, d: &str, _f: u32) -> ui_api::CvarValue {
        ui_api::CvarValue {
            string: d.to_string(),
            ..ui_api::CvarValue::default()
        }
    }
    fn cvar_update(&mut self, _n: &str) -> ui_api::CvarValue {
        ui_api::CvarValue::default()
    }
    fn cvar_set(&mut self, _n: &str, _v: &str) {}
    fn cvar_string(&mut self, _n: &str) -> String {
        String::new()
    }
    fn cvar_value(&mut self, _n: &str) -> f32 {
        0.0
    }
    fn cmd_execute_text(
        &mut self,
        _mode: ui_api::ExecMode,
        _command: &str,
    ) -> Result<ui_api::UiStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn argv(&mut self) -> Vec<String> {
        Vec::new()
    }
    fn update_screen(&mut self) -> Result<ui_api::UiStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
    fn gl_config(&mut self) -> ui_api::GlConfig {
        ui_api::GlConfig::default()
    }
    fn client_state(&mut self) -> ui_api::ClientState {
        ui_api::ClientState::default()
    }
    fn configstring(&mut self, _index: usize) -> String {
        String::new()
    }
    fn clipboard(&mut self) -> String {
        String::new()
    }
    fn register_model(&mut self, _n: &str) -> ui_api::ModelHandle {
        ui_api::ModelHandle::default()
    }
    fn register_skin(&mut self, _n: &str) -> ui_api::SkinHandle {
        ui_api::SkinHandle::default()
    }
    fn register_shader_no_mip(&mut self, _n: &str) -> ui_api::ShaderHandle {
        ui_api::ShaderHandle::default()
    }
    fn register_font(&mut self, _n: &str, _p: i32) -> ui_api::FontHandle {
        ui_api::FontHandle::default()
    }
    fn model_bounds(&mut self, _m: ui_api::ModelHandle) -> (ui_api::Vec3, ui_api::Vec3) {
        ([0.0; 3], [0.0; 3])
    }
    fn clear_scene(&mut self) {}
    fn render_scene(&mut self, _view: &ui_api::SceneView) {}
    fn set_color(&mut self, _color: Option<[f32; 4]>) {}
    fn draw_stretch_pic(
        &mut self,
        _x: f32,
        _y: f32,
        _w: f32,
        _h: f32,
        _s1: f32,
        _t1: f32,
        _s2: f32,
        _t2: f32,
        _shader: ui_api::ShaderHandle,
    ) {
    }
    fn remap_shader(&mut self, _o: &str, _n: &str, _t: &str) {}
    fn register_sound(&mut self, _n: &str) -> ui_api::SoundHandle {
        ui_api::SoundHandle::default()
    }
    fn start_local_sound(&mut self, _s: ui_api::SoundHandle, _c: i32) {}
    fn start_background_track(&mut self, _i: &str, _l: &str) {}
    fn stop_background_track(&mut self) {}
    fn key_is_down(&mut self, _k: i32) -> bool {
        false
    }
    fn key_binding(&mut self, _k: i32) -> String {
        String::new()
    }
    fn set_key_binding(&mut self, _k: i32, _b: &str) {}
    fn key_name(&mut self, _k: i32) -> String {
        String::new()
    }
    fn key_catcher(&mut self) -> i32 {
        0
    }
    fn set_key_catcher(&mut self, _c: i32) {}
    fn clear_key_states(&mut self) {}
    fn read_file(&mut self, _n: &str) -> Option<Vec<u8>> {
        None
    }
    fn file_list(&mut self, _d: &str, _e: &str) -> Vec<String> {
        Vec::new()
    }
    fn resume(&mut self, _call: UiCall, _answer: UiAnswer) -> Result<ui_api::UiStep, ModuleFault> {
        Ok(HostStep::Done(()))
    }
}

#[test]
fn ui_scaffold_answers_match_guest() {
    let mut ui = pushcube_ui::PushcubeUi::new();
    let mut host = RecordingUiHost { log: Vec::new() };
    ui.dispatch(
        &mut host,
        UiCall::Init {
            in_game_load: false,
        },
    )
    .unwrap();
    assert_eq!(
        host.log,
        vec!["trap_Print \"pushcube ui: initialized\\n\"".to_string()]
    );
    assert_eq!(
        ui.dispatch(&mut host, UiCall::IsFullscreen).unwrap(),
        UiAnswer::IsFullscreen(false)
    );
    assert_eq!(
        ui.dispatch(&mut host, UiCall::HasUniqueCdKey).unwrap(),
        UiAnswer::HasUniqueCdKey(false)
    );
    assert_eq!(
        ui.dispatch(&mut host, UiCall::ConsoleCommand { real_time_ms: 0 })
            .unwrap(),
        UiAnswer::ConsoleCommand { handled: false }
    );
    ui.dispatch(&mut host, UiCall::Refresh { time_ms: 100 })
        .unwrap();
    ui.dispatch(&mut host, UiCall::Shutdown).unwrap();
}

#[test]
fn template_drive_and_wiring() {
    // Template game through the same recording host shape.
    let mut game = template_game::TemplateGame::new();
    let mut host = RecordingGameHost::new();
    game.dispatch(
        &mut host,
        GameCall::Init {
            level_time_ms: 1000,
            random_seed: 42,
            restart: false,
        },
    )
    .unwrap();
    game.dispatch(
        &mut host,
        GameCall::RunFrame {
            level_time_ms: 1050,
        },
    )
    .unwrap();
    game.dispatch(&mut host, GameCall::Shutdown { restart: false })
        .unwrap();
    assert_eq!(
        host.log,
        vec![
            "trap_Print \"template: game initialized\\n\"".to_string(),
            "trap_Print \"template: shutdown\\n\"".to_string(),
        ]
    );
    assert_eq!(game.frames(), 1);

    // App wiring: asset overlay plus native registration,
    // and the template spec constructs too.
    let config = composition_config();
    assert_eq!(config.assets.fs_game, "pushcube");
    // Mod over the OpenArena assets: baseoa packs first,
    // the asset-only pushcube overlay last.
    assert_eq!(config.assets.packs.len(), engine::BASEOA_PAKS.len() + 1);
    assert_eq!(config.assets.packs[0], "baseoa/pak0.pk3");
    assert_eq!(
        config.assets.packs.last().map(String::as_str),
        Some("pushcube/pak0.pk3")
    );
    assert!(config.modules.is_some());
    let mut set = engine::modules::construct_modules(&module_spec());
    let mut count = usize::MAX;
    set.game
        .with_world_entities(&mut |world| count = world.count());
    assert_eq!(count, 0, "uninitialized native game lends an empty world");
    let _template_set = engine::modules::construct_modules(&template_module_spec());
}
