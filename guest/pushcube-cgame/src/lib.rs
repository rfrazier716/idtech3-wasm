//! Push-cube cgame module in Rust: the M4 proof guest.
//!
//! This is a behavior port of `examples/push-cube/code/cgame/
//! pushcube_cgame.c`. Same snapshot handling, same naive prediction,
//! same scene submission, same HUD, same print strings. It compiles
//! to an ordinary `cgame.qvm` through the guest pipeline (rustc to
//! wasm32 as an invisible intermediate, `tools/wasm2qvm` translation,
//! q3asm with the generated cgame syscall table) and runs beside
//! either the Rust or the C game module in the pk3 overlays
//! `examples/push-cube/build-rust.py` packages.
//!
//! Trap declarations come from the M1 generated bindings; shared
//! struct layouts are in `types.rs` with size/offset assertions.
//!
//! Math note: the C module's sin/cos/atan2/sqrt resolve to the shared
//! guest trap symbols (the bg_lib table versions are `#if 0` in
//! bg_lib.c), so this port calls the same traps instead of the
//! runtime polynomials. AngleVectors/AnglesToAxis below reproduce
//! q_math.c's float operation order on those trap values, which is
//! what makes the submitted refdef/refEntity bytes match the C
//! module's bit for bit in the native check. The `__qvm_` link names
//! are the runtime's pattern for math traps: plain `sin`/`cos` import
//! names risk compiler-builtins shadowing, and the translator maps
//! `__qvm_sin` back to the equ symbol `sin`.
//!
//! State shape note: two snapshots plus the gameState and glconfig
//! make the state about 138 KiB, larger than the 64 KiB shadow
//! stack, so the cell holds a `Box<Cgame>` allocated zeroed in
//! place; constructing the value on the stack first would overflow
//! it. Dispatch itself is in place and never moves the state.

#![no_std]

extern crate alloc;

mod types;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::ffi::c_char;
use qvm_runtime::math;
use types::*;

#[path = "../../../harness/checks/qvm-traps/generated/cgame_traps.rs"]
mod traps;

extern "C" {
    #[link_name = "__qvm_sin"]
    fn trap_sin(x: f32) -> f32;
    #[link_name = "__qvm_cos"]
    fn trap_cos(x: f32) -> f32;
    #[link_name = "__qvm_atan2"]
    fn trap_atan2(y: f32, x: f32) -> f32;
}

// State box (about 138 KiB) plus formatting headroom. BSS cost, not
// file size; see guest/README.md memory layout.
qvm_runtime::arena_allocator!(384 * 1024);
qvm_runtime::panic_handler!();
qvm_runtime::guest_state!(Box<Cgame>);

const PLAYER_LOWER_MODEL: &str = "models/players/sarge/lower.md3";
const PLAYER_UPPER_MODEL: &str = "models/players/sarge/upper.md3";
const PLAYER_HEAD_MODEL: &str = "models/players/sarge/head.md3";
// Idle pose frames for sarge; derivation in the C source.
const PLAYER_TORSO_FRAME: i32 = 151;
const PLAYER_LEGS_FRAME: i32 = 171;

const MAX_INLINE_MODELS: usize = 64;

struct Cgame {
    client_num: i32,
    glconfig: Glconfig,
    game_state: GameState,
    inline_models: [i32; MAX_INLINE_MODELS],
    player_lower_model: i32,
    player_upper_model: i32,
    player_head_model: i32,
    crosshair_shader: i32,
    charset_shader: i32,
    cur_snapshot: Snapshot,
    prev_snapshot: Snapshot,
    have_cur_snapshot: bool,
    have_prev_snapshot: bool,
    last_snapshot_num: i32,
    last_server_command_seq: i32,
    predicted_origin: Vec3,
    predicted_velocity: Vec3,
    predicted_view_angles: Vec3,
    have_view_angles: bool,
    prediction_valid: bool,
    last_predicted_cmd_num: i32,
    last_predicted_cmd_time: i32,
}

impl Cgame {
    fn new() -> Box<Cgame> {
        // All-zero is the C module's static initial state. Allocate
        // zeroed in place: the value is larger than the shadow stack.
        let layout = alloc::alloc::Layout::new::<Cgame>();
        let ptr = unsafe { alloc::alloc::alloc_zeroed(layout) } as *mut Cgame;
        if ptr.is_null() {
            qvm_runtime::fatal(b"pushcube cgame: out of memory\0");
        }
        unsafe { Box::from_raw(ptr) }
    }

    /// Configstrings arrive inside the gameState as offsets into a
    /// string pool. Out-of-range index or offset reads as empty,
    /// where the C code trusts the engine's offsets.
    fn config_string(&self, index: usize) -> &[u8] {
        if index >= MAX_CONFIGSTRINGS {
            return b"";
        }
        let offset = self.game_state.string_offsets[index];
        if offset < 0 || offset as usize >= MAX_GAMESTATE_CHARS {
            return b"";
        }
        // Generated shared types spell C char as c_char (i8 on this
        // target); the pool is bytes.
        let pool: &[u8] = unsafe {
            core::slice::from_raw_parts(
                self.game_state.string_data.as_ptr().add(offset as usize) as *const u8,
                MAX_GAMESTATE_CHARS - offset as usize,
            )
        };
        let end = pool.iter().position(|&b| b == 0).unwrap_or(pool.len());
        &pool[..end]
    }

    /// Inline brush models are registered by name: "*1" is the first
    /// brush entity in the BSP, which is our cube. Cache by
    /// modelindex so a map with several cubes just works.
    fn inline_model(&mut self, modelindex: i32) -> i32 {
        if modelindex < 1 || modelindex as usize >= MAX_INLINE_MODELS {
            return 0;
        }
        let slot = &mut self.inline_models[modelindex as usize];
        if *slot == 0 {
            let mut name = String::from("*");
            push_i32(&mut name, modelindex);
            *slot = register_model(&name);
        }
        *slot
    }

    fn init(&mut self, server_message_num: i32, server_command_sequence: i32,
            client_num: i32) {
        self.client_num = client_num;
        self.inline_models = [0; MAX_INLINE_MODELS];
        self.have_cur_snapshot = false;
        self.have_prev_snapshot = false;
        self.last_snapshot_num = server_message_num;
        self.last_server_command_seq = server_command_sequence;
        self.prediction_valid = false;
        self.have_view_angles = false;
        self.last_predicted_cmd_num = 0;
        self.last_predicted_cmd_time = 0;

        unsafe {
            traps::trap_GetGlconfig(
                &mut self.glconfig as *mut Glconfig as *mut traps::Glconfig);
            traps::trap_GetGameState(
                &mut self.game_state as *mut GameState as *mut traps::GameState);
        }
        let serverinfo = self.config_string(CS_SERVERINFO).to_vec();
        let mapname = info_value_for_key(&serverinfo, b"mapname");
        // Com_sprintf into char[MAX_QPATH]: at most 63 chars plus NUL.
        let mut map_path = String::from("maps/");
        map_path.push_str(&String::from_utf8_lossy(&mapname));
        map_path.push_str(".bsp");
        map_path.truncate(MAX_QPATH - 1);

        let map_path_z = nul(&map_path);
        unsafe {
            traps::trap_CM_LoadMap(map_path_z.as_ptr() as *const c_char);
            traps::trap_R_LoadWorldMap(map_path_z.as_ptr() as *const c_char);
        }

        self.inline_model(1);
        self.player_lower_model = register_model(PLAYER_LOWER_MODEL);
        self.player_upper_model = register_model(PLAYER_UPPER_MODEL);
        self.player_head_model = register_model(PLAYER_HEAD_MODEL);
        self.crosshair_shader = register_shader("gfx/2d/crosshaira");
        self.charset_shader = register_shader("gfx/2d/bigchars");

        let mut line = String::from("pushcube cgame: initialized for ");
        line.push_str(&map_path);
        line.push_str(", client ");
        push_i32(&mut line, self.client_num);
        line.push('\n');
        print(&line);
    }

    /// Fetch the newest snapshot if there is one, shifting the old
    /// current snapshot into prev for interpolation, drain server
    /// commands up to its sequence, and blend prediction toward the
    /// snapshot's ground truth (snap outright past 128 units of
    /// error: spawn or teleport).
    fn update_snapshots(&mut self) {
        let mut snapshot_num = 0;
        let mut snapshot_time = 0;
        unsafe {
            traps::trap_GetCurrentSnapshotNumber(&mut snapshot_num,
                                                 &mut snapshot_time);
        }
        if snapshot_num == self.last_snapshot_num && self.have_cur_snapshot {
            return;
        }
        if self.have_cur_snapshot {
            self.prev_snapshot = self.cur_snapshot;
            self.have_prev_snapshot = true;
        }
        let ok = unsafe {
            traps::trap_GetSnapshot(
                snapshot_num,
                &mut self.cur_snapshot as *mut Snapshot as *mut traps::Snapshot)
        };
        if ok == 0 {
            self.have_cur_snapshot = false;
            self.have_prev_snapshot = false;
            return;
        }
        self.last_snapshot_num = snapshot_num;
        self.have_cur_snapshot = true;

        while self.last_server_command_seq
            < self.cur_snapshot.server_command_sequence
        {
            self.last_server_command_seq += 1;
            unsafe {
                traps::trap_GetServerCommand(self.last_server_command_seq);
            }
        }

        if !self.prediction_valid {
            self.predicted_origin = self.cur_snapshot.ps.origin;
            self.predicted_velocity = self.cur_snapshot.ps.velocity;
            self.prediction_valid = true;
        } else {
            let error = sub(self.cur_snapshot.ps.origin, self.predicted_origin);
            if length(error) > 128.0 {
                self.predicted_origin = self.cur_snapshot.ps.origin;
                self.predicted_velocity = self.cur_snapshot.ps.velocity;
                self.have_view_angles = false;
            } else {
                self.predicted_origin = ma(self.predicted_origin, 0.35, error);
            }
        }
    }

    fn prev_entity(&self, number: i32) -> Option<EntityState> {
        if !self.have_prev_snapshot {
            return None;
        }
        let count = clamp_count(self.prev_snapshot.num_entities);
        self.prev_snapshot.entities[..count]
            .iter()
            .find(|e| e.number == number)
            .copied()
    }

    /// Naive prediction: integrate the newest usercmd once, wish
    /// direction from view yaw and move axes, horizontal velocity
    /// eased toward wish velocity, no collision. The newest command
    /// also carries the freshest view angles, remembered so render
    /// frames with no new command do not judder back to the
    /// snapshot's older angles.
    fn update_prediction(&mut self, view_angles: &mut Vec3) {
        let cmd_num = unsafe { traps::trap_GetCurrentCmdNumber() };
        if cmd_num <= self.last_predicted_cmd_num {
            return;
        }
        let mut cmd = UserCmd::default();
        let ok = unsafe {
            traps::trap_GetUserCmd(
                cmd_num,
                &mut cmd as *mut UserCmd as *mut traps::Usercmd)
        };
        if ok == 0 {
            return;
        }
        self.last_predicted_cmd_num = cmd_num;

        let delta_angles = self.cur_snapshot.ps.delta_angles;
        for i in 0..3 {
            view_angles[i] = short2angle(cmd.angles[i] + delta_angles[i]);
        }
        self.predicted_view_angles = *view_angles;
        self.have_view_angles = true;

        if self.last_predicted_cmd_time == 0 {
            self.last_predicted_cmd_time = cmd.server_time;
            return;
        }
        let dt = clamp(
            (cmd.server_time - self.last_predicted_cmd_time) as f32 / 1000.0,
            0.0,
            0.1,
        );
        self.last_predicted_cmd_time = cmd.server_time;
        if dt <= 0.0 || !self.prediction_valid {
            return;
        }

        let (forward, right) = angle_vectors([0.0, view_angles[YAW], 0.0]);
        let mut wish_dir = [
            forward[0] * cmd.forwardmove as f32
                + right[0] * cmd.rightmove as f32,
            forward[1] * cmd.forwardmove as f32
                + right[1] * cmd.rightmove as f32,
            0.0,
        ];
        normalize(&mut wish_dir);
        // 320 is the game module's MOVE_SPEED; keep the two in sync.
        let wish_vel = scale(
            wish_dir,
            320.0 * if cmd.forwardmove != 0 || cmd.rightmove != 0 {
                1.0
            } else {
                0.0
            },
        );

        let blend = clamp(10.0 * dt, 0.0, 1.0);
        self.predicted_velocity[0] +=
            (wish_vel[0] - self.predicted_velocity[0]) * blend;
        self.predicted_velocity[1] +=
            (wish_vel[1] - self.predicted_velocity[1]) * blend;
        self.predicted_origin =
            ma(self.predicted_origin, dt, self.predicted_velocity);
    }

    fn add_player_to_scene(&self, state: &EntityState, origin: Vec3) {
        if self.player_lower_model == 0 {
            return;
        }
        // Face the way the player is looking, yaw only.
        let angles = [0.0, state.angles[YAW], 0.0];

        let mut lower = init_ref_entity(self.player_lower_model, origin, angles);
        lower.frame = PLAYER_LEGS_FRAME;
        lower.oldframe = PLAYER_LEGS_FRAME;
        add_ref_entity(&lower);

        if self.player_upper_model == 0 {
            return;
        }
        let mut upper = init_ref_entity(self.player_upper_model, origin, angles);
        upper.frame = PLAYER_TORSO_FRAME;
        upper.oldframe = PLAYER_TORSO_FRAME;
        position_on_tag(&mut upper, &lower, "tag_torso");
        add_ref_entity(&upper);

        if self.player_head_model == 0 {
            return;
        }
        let mut head = init_ref_entity(self.player_head_model, origin, angles);
        head.frame = 0;
        head.oldframe = 0;
        position_on_tag(&mut head, &upper, "tag_head");
        add_ref_entity(&head);
    }

    fn add_entities_to_scene(&mut self, lerp_frac: f32) {
        let count = clamp_count(self.cur_snapshot.num_entities);
        for i in 0..count {
            let state = self.cur_snapshot.entities[i];
            // Interpolate the origin between snapshots. A cube's
            // entityState origin is its displacement from the
            // authored brush position, exactly what the renderer's
            // inline-model transform expects.
            let mut origin = state.origin;
            if lerp_frac < 1.0 {
                if let Some(prev) = self.prev_entity(state.number) {
                    for axis in 0..3 {
                        origin[axis] = prev.origin[axis]
                            + (state.origin[axis] - prev.origin[axis])
                                * lerp_frac;
                    }
                }
            }

            if state.e_type == ET_MOVER {
                let model = self.inline_model(state.modelindex);
                if model == 0 {
                    continue;
                }
                // Cubes never rotate in this toy.
                let re = init_ref_entity(model, origin, [0.0; 3]);
                add_ref_entity(&re);
            } else if state.e_type == ET_PLAYER {
                // Skip our own body: the camera is inside its head.
                if state.number == self.client_num {
                    continue;
                }
                self.add_player_to_scene(&state, origin);
            }
            // Everything else is not part of the toy and is ignored.
        }
    }

    fn draw_pic_640(&self, x: f32, y: f32, w: f32, h: f32,
                    s1: f32, t1: f32, s2: f32, t2: f32, shader: i32) {
        let scale_x = self.glconfig.vid_width as f32 / 640.0;
        let scale_y = self.glconfig.vid_height as f32 / 480.0;
        unsafe {
            traps::trap_R_DrawStretchPic(
                x * scale_x,
                y * scale_y,
                w * scale_x,
                h * scale_y,
                s1,
                t1,
                s2,
                t2,
                shader,
            );
        }
    }

    fn draw_string_640(&self, x: f32, y: f32, text: &str) {
        if self.charset_shader == 0 {
            return;
        }
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            let ch = byte as i32;
            if ch != ' ' as i32 {
                let row = ch >> 4;
                let col = ch & 15;
                self.draw_pic_640(
                    x + i as f32 * 16.0,
                    y,
                    16.0,
                    16.0,
                    col as f32 * 0.0625,
                    row as f32 * 0.0625,
                    (col + 1) as f32 * 0.0625,
                    (row + 1) as f32 * 0.0625,
                    self.charset_shader,
                );
            }
        }
    }

    fn draw_hud(&self) {
        let white = [1.0f32; 4];
        unsafe { traps::trap_R_SetColor(white.as_ptr()) };
        if self.crosshair_shader != 0 {
            self.draw_pic_640(320.0 - 12.0, 240.0 - 12.0, 24.0, 24.0,
                              0.0, 0.0, 1.0, 1.0, self.crosshair_shader);
        }
        self.draw_string_640(16.0, 16.0, "PUSH THE CUBE");
        unsafe { traps::trap_R_SetColor(core::ptr::null()) };
    }

    fn draw_active_frame(&mut self, server_time: i32) {
        self.update_snapshots();
        if !self.have_cur_snapshot {
            // No snapshot yet (still connecting): draw nothing
            // rather than a scene from a made-up camera.
            return;
        }

        let mut view_angles = if self.have_view_angles {
            self.predicted_view_angles
        } else {
            self.cur_snapshot.ps.viewangles
        };
        self.update_prediction(&mut view_angles);

        let lerp_frac = if self.have_prev_snapshot
            && self.cur_snapshot.server_time > self.prev_snapshot.server_time
        {
            clamp(
                (server_time - self.prev_snapshot.server_time) as f32
                    / (self.cur_snapshot.server_time
                        - self.prev_snapshot.server_time) as f32,
                0.0,
                1.0,
            )
        } else {
            1.0
        };

        unsafe { traps::trap_R_ClearScene() };
        self.add_entities_to_scene(lerp_frac);

        let mut refdef = Refdef::default();
        refdef.x = 0;
        refdef.y = 0;
        refdef.width = self.glconfig.vid_width;
        refdef.height = self.glconfig.vid_height;
        refdef.fov_x = 90.0;
        // tan(fov_y/2) = tan(fov_x/2) * height/width, tan(45) = 1.
        // RAD2DEG(a) is ((a * 180) / pi) in q_shared.h.
        refdef.fov_y = (2.0
            * unsafe {
                trap_atan2(self.glconfig.vid_height as f32,
                           self.glconfig.vid_width as f32)
            }
            * 180.0)
            / core::f32::consts::PI;
        refdef.vieworg = self.predicted_origin;
        refdef.vieworg[2] += if self.cur_snapshot.ps.viewheight != 0 {
            self.cur_snapshot.ps.viewheight
        } else {
            DEFAULT_VIEWHEIGHT
        } as f32;
        refdef.viewaxis = angles_to_axis(view_angles);
        refdef.time = server_time;
        refdef.areamask = self.cur_snapshot.areamask;

        unsafe {
            traps::trap_R_RenderScene(
                &refdef as *const Refdef as *const traps::Refdef);
        }
        self.draw_hud();
    }

    fn handle(&mut self, args: &[i32; 13]) -> i32 {
        match args[0] {
            CG_INIT => {
                self.init(args[1], args[2], args[3]);
                0
            }
            CG_SHUTDOWN => 0,
            // qfalse: not a command we recognize.
            CG_CONSOLE_COMMAND => 0,
            CG_DRAW_ACTIVE_FRAME => {
                self.draw_active_frame(args[1]);
                0
            }
            CG_CROSSHAIR_PLAYER => -1,
            CG_LAST_ATTACKER => -1,
            CG_KEY_EVENT | CG_MOUSE_EVENT | CG_EVENT_HANDLING => 0,
            command => {
                let mut line =
                    String::from("pushcube cgame: unknown vmMain command ");
                push_i32(&mut line, command);
                line.push('\n');
                print(&line);
                -1
            }
        }
    }
}

qvm_runtime::vm_main!(|args: &[i32; 13]| {
    qvm_runtime::dispatch(
        args,
        &STATE,
        |slot, _| { slot.write(Cgame::new()); },
        |cgame: &mut Box<Cgame>, args| cgame.handle(args),
        // No trap this module calls re-enters vmMain; a nested
        // activation is answered without touching state.
        |_| -1,
    )
});

// ------------------------------------------------------------- helpers

fn clamp_count(num_entities: i32) -> usize {
    // The C loop trusts numEntities; clamping to the array the engine
    // filled is the same behavior for every valid snapshot.
    num_entities.clamp(0, MAX_ENTITIES_IN_SNAPSHOT as i32) as usize
}

fn clamp(value: f32, low: f32, high: f32) -> f32 {
    if value < low {
        low
    } else if value > high {
        high
    } else {
        value
    }
}

fn nul(text: &str) -> Vec<u8> {
    let mut buf = Vec::from(text.as_bytes());
    buf.push(0);
    buf
}

fn print(text: &str) {
    let buf = nul(text);
    unsafe { traps::trap_Print(buf.as_ptr() as *const c_char) };
}

fn register_model(name: &str) -> i32 {
    let buf = nul(name);
    unsafe { traps::trap_R_RegisterModel(buf.as_ptr() as *const c_char) }
}

fn register_shader(name: &str) -> i32 {
    let buf = nul(name);
    unsafe { traps::trap_R_RegisterShader(buf.as_ptr() as *const c_char) }
}

fn add_ref_entity(re: &RefEntity) {
    unsafe {
        traps::trap_R_AddRefEntityToScene(
            re as *const RefEntity as *const traps::RefEntity);
    }
}

/// Info_ValueForKey for the well-formed info strings the engine
/// maintains: backslash-separated key/value pairs, key compared
/// case-insensitively (Q_stricmp), empty when absent. Oversize input
/// is the C code's Com_Error, kept.
fn info_value_for_key(info: &[u8], key: &[u8]) -> Vec<u8> {
    if info.len() >= BIG_INFO_STRING {
        qvm_runtime::fatal(b"Info_ValueForKey: oversize infostring\0");
    }
    let mut rest = if info.first() == Some(&b'\\') {
        &info[1..]
    } else {
        info
    };
    loop {
        let Some(sep) = rest.iter().position(|&b| b == b'\\') else {
            return Vec::new();
        };
        let (found_key, after_key) = rest.split_at(sep);
        let after_key = &after_key[1..];
        let end = after_key
            .iter()
            .position(|&b| b == b'\\')
            .unwrap_or(after_key.len());
        let (value, after_value) = after_key.split_at(end);
        if found_key.eq_ignore_ascii_case(key) {
            return value.to_vec();
        }
        if end == after_key.len() {
            return Vec::new();
        }
        rest = &after_value[1..];
    }
}

fn init_ref_entity(model: i32, origin: Vec3, angles: Vec3) -> RefEntity {
    let mut re = RefEntity::default();
    re.re_type = RT_MODEL;
    re.h_model = model;
    re.origin = origin;
    re.oldorigin = origin;
    re.lighting_origin = origin;
    re.axis = angles_to_axis(angles);
    re.shader_rgba = [255; 4];
    re
}

/// Position a child model part on a named tag of its parent part
/// (upstream CG_PositionEntityOnTag minus animation blending, as in
/// the C module).
fn position_on_tag(child: &mut RefEntity, parent: &RefEntity, tag_name: &str) {
    let mut tag = Orientation::default();
    let name = nul(tag_name);
    unsafe {
        traps::trap_R_LerpTag(
            &mut tag as *mut Orientation as *mut traps::Orientation,
            parent.h_model,
            parent.oldframe,
            parent.frame,
            1.0 - parent.backlerp,
            name.as_ptr() as *const c_char,
        );
    }
    for i in 0..3 {
        child.origin[i] = parent.origin[i]
            + tag.origin[0] * parent.axis[0][i]
            + tag.origin[1] * parent.axis[1][i]
            + tag.origin[2] * parent.axis[2][i];
        child.axis[i][0] = tag.axis[i][0] * parent.axis[0][0]
            + tag.axis[i][1] * parent.axis[1][0]
            + tag.axis[i][2] * parent.axis[2][0];
        child.axis[i][1] = tag.axis[i][0] * parent.axis[0][1]
            + tag.axis[i][1] * parent.axis[1][1]
            + tag.axis[i][2] * parent.axis[2][1];
        child.axis[i][2] = tag.axis[i][0] * parent.axis[0][2]
            + tag.axis[i][1] * parent.axis[1][2]
            + tag.axis[i][2] * parent.axis[2][2];
    }
    child.oldorigin = child.origin;
    child.lighting_origin = child.origin;
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn ma(a: Vec3, s: f32, b: Vec3) -> Vec3 {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

fn length(a: Vec3) -> f32 {
    math::sqrtf(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
}

/// VectorNormalize: returns the original length.
fn normalize(v: &mut Vec3) -> f32 {
    let mut len = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len != 0.0 {
        let ilength = 1.0 / math::sqrtf(len);
        len *= ilength;
        *v = scale(*v, ilength);
    }
    len
}

/// q_math.c AngleVectors, forward and right only, float operation
/// order preserved. The angle scale is (M_PI * 2 / 360) folded to
/// f32, which is what q3lcc emits for the C expression.
fn angle_vectors(angles: Vec3) -> (Vec3, Vec3) {
    const DEG2RAD: f32 = core::f32::consts::TAU / 360.0;
    let angle = angles[YAW] * DEG2RAD;
    let sy = unsafe { trap_sin(angle) };
    let cy = unsafe { trap_cos(angle) };
    let angle = angles[PITCH] * DEG2RAD;
    let sp = unsafe { trap_sin(angle) };
    let cp = unsafe { trap_cos(angle) };
    let angle = angles[ROLL] * DEG2RAD;
    let sr = unsafe { trap_sin(angle) };
    let cr = unsafe { trap_cos(angle) };

    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    (forward, right)
}

/// q_math.c AnglesToAxis: axis[1] is negated right.
fn angles_to_axis(angles: Vec3) -> [Vec3; 3] {
    const DEG2RAD: f32 = core::f32::consts::TAU / 360.0;
    let angle = angles[YAW] * DEG2RAD;
    let sy = unsafe { trap_sin(angle) };
    let cy = unsafe { trap_cos(angle) };
    let angle = angles[PITCH] * DEG2RAD;
    let sp = unsafe { trap_sin(angle) };
    let cp = unsafe { trap_cos(angle) };
    let angle = angles[ROLL] * DEG2RAD;
    let sr = unsafe { trap_sin(angle) };
    let cr = unsafe { trap_cos(angle) };

    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    let up = [
        cr * sp * cy + -sr * -sy,
        cr * sp * sy + -sr * cy,
        cr * cp,
    ];
    // VectorSubtract(vec3_origin, right): 0.0 - 0.0 is +0.0 where
    // negation would give -0.0, and the submitted bytes differ.
    [forward, [0.0 - right[0], 0.0 - right[1], 0.0 - right[2]], up]
}

fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}

/// Integer formatting without core::fmt, as in pushcube-game: float
/// formatting through format! pulls in conversions the translator
/// rejects, and this module only formats integers.
fn push_i32(out: &mut String, value: i32) {
    let mut buf = [0u8; 12];
    let mut n = (value as i64).unsigned_abs();
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        out.push('-');
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}
