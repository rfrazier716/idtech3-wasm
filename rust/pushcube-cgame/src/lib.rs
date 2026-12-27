//! Push-cube cgame module as a safe Rust SDK crate.
//!
//! The same presentation as `guest/pushcube-cgame` (itself
//! a port of `examples/push-cube/code/cgame/
//! pushcube_cgame.c`): snapshot interpolation, naive
//! own-player prediction, scene submission, HUD, same
//! print strings. What changed is the boundary. The
//! cgame observes the world only through borrowed
//! snapshot views, configstrings, and host queries; its
//! crate cannot name the game contract or any engine
//! crate, so there is no path from here to server entity
//! state except the snapshot the engine hands it. That
//! separation is what prediction and multiplayer rest on,
//! and the dependency DAG enforces it.
//!
//! Math comes from the one deterministic math crate
//! through the cgame API re-export, instead of sin/cos/
//! atan2 traps. AngleVectors and AnglesToAxis reproduce
//! q_math.c's float operation order on those values.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use cgame_api::sdk_types::{entity_state, player_state};
use cgame_api::{
    CgameAnswer, CgameCall, CgameHost, CgameModule, EntityState, ModelHandle, ModuleFault,
    PlayerState, RefEntity, SceneView, ShaderHandle, Vec3, math,
};
use pushcube_shared::{
    CHARSET_SHADER, CROSSHAIR_SHADER, CS_SERVERINFO, DEFAULT_VIEWHEIGHT, ET_MOVER, ET_PLAYER,
    HUD_TEXT, PLAYER_HEAD_MODEL, PLAYER_LEGS_FRAME, PLAYER_LOWER_MODEL, PLAYER_TORSO_FRAME,
    PLAYER_UPPER_MODEL,
};

const MAX_QPATH: usize = 64;
const BIG_INFO_STRING: usize = 8192;
const MAX_INLINE_MODELS: usize = 64;
const PITCH: usize = 0;
const YAW: usize = 1;
const ROLL: usize = 2;

/// One snapshot copied out of the borrowed view. The QVM
/// form copied a 53,772-byte struct into guest memory; a
/// native cgame copies only the valid entity slice and
/// the player state it interpolates from.
struct Snapshot {
    server_time_ms: i32,
    areamask: [u8; 32],
    player_state: PlayerState,
    entities: Vec<EntityState>,
    server_command_sequence: i32,
}

pub struct PushcubeCgame {
    client_num: i32,
    vid_width: i32,
    vid_height: i32,
    inline_models: [ModelHandle; MAX_INLINE_MODELS],
    player_lower_model: ModelHandle,
    player_upper_model: ModelHandle,
    player_head_model: ModelHandle,
    crosshair_shader: ShaderHandle,
    charset_shader: ShaderHandle,
    cur_snapshot: Option<Snapshot>,
    prev_snapshot: Option<Snapshot>,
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

impl Default for PushcubeCgame {
    fn default() -> Self {
        Self::new()
    }
}

impl PushcubeCgame {
    pub fn new() -> Self {
        Self {
            client_num: 0,
            vid_width: 0,
            vid_height: 0,
            inline_models: [ModelHandle::default(); MAX_INLINE_MODELS],
            player_lower_model: ModelHandle::default(),
            player_upper_model: ModelHandle::default(),
            player_head_model: ModelHandle::default(),
            crosshair_shader: ShaderHandle::default(),
            charset_shader: ShaderHandle::default(),
            cur_snapshot: None,
            prev_snapshot: None,
            last_snapshot_num: 0,
            last_server_command_seq: 0,
            predicted_origin: [0.0; 3],
            predicted_velocity: [0.0; 3],
            predicted_view_angles: [0.0; 3],
            have_view_angles: false,
            prediction_valid: false,
            last_predicted_cmd_num: 0,
            last_predicted_cmd_time: 0,
        }
    }

    /// Inline brush models are registered by name: "*1" is
    /// the first brush entity in the BSP, which is our
    /// cube. Cache by modelindex so a map with several
    /// cubes just works.
    fn inline_model(&mut self, host: &mut dyn CgameHost, modelindex: i32) -> ModelHandle {
        if modelindex < 1 || modelindex as usize >= MAX_INLINE_MODELS {
            return ModelHandle::default();
        }
        let slot = &mut self.inline_models[modelindex as usize];
        if slot.is_none() {
            *slot = host.register_model(&alloc::format!("*{modelindex}"));
        }
        *slot
    }

    fn init(
        &mut self,
        host: &mut dyn CgameHost,
        server_message_num: i32,
        server_command_sequence: i32,
        client_num: i32,
    ) -> Result<(), ModuleFault> {
        self.client_num = client_num;
        self.inline_models = [ModelHandle::default(); MAX_INLINE_MODELS];
        self.cur_snapshot = None;
        self.prev_snapshot = None;
        self.last_snapshot_num = server_message_num;
        self.last_server_command_seq = server_command_sequence;
        self.prediction_valid = false;
        self.have_view_angles = false;
        self.last_predicted_cmd_num = 0;
        self.last_predicted_cmd_time = 0;

        let (width, height, _aspect) = host.gl_config();
        self.vid_width = width;
        self.vid_height = height;
        let serverinfo = host.configstring(CS_SERVERINFO);
        let mapname = info_value_for_key(serverinfo.as_bytes(), b"mapname")?;
        // Com_sprintf into char[MAX_QPATH]: at most 63
        // chars plus NUL.
        let map_path: String = alloc::format!("maps/{}.bsp", String::from_utf8_lossy(&mapname))
            .chars()
            .take(MAX_QPATH - 1)
            .collect();

        // One typed call where the QVM cgame made two
        // traps (CM_LoadMap and R_LoadWorldMap): both load
        // the same BSP, and the host contract collapsed
        // them.
        host.load_map(&map_path);

        self.inline_model(host, 1);
        self.player_lower_model = host.register_model(PLAYER_LOWER_MODEL);
        self.player_upper_model = host.register_model(PLAYER_UPPER_MODEL);
        self.player_head_model = host.register_model(PLAYER_HEAD_MODEL);
        self.crosshair_shader = host.register_shader(CROSSHAIR_SHADER);
        self.charset_shader = host.register_shader(CHARSET_SHADER);

        host.print(&alloc::format!(
            "pushcube cgame: initialized for {}, client {}\n",
            map_path,
            self.client_num
        ));
        Ok(())
    }

    /// Fetch the newest snapshot if there is one, shifting
    /// the old current snapshot into prev for
    /// interpolation, drain server commands up to its
    /// sequence, and blend prediction toward the snapshot's
    /// ground truth (snap outright past 128 units of error:
    /// spawn or teleport).
    fn update_snapshots(&mut self, host: &mut dyn CgameHost) {
        let (snapshot_num, _snapshot_time) = host.current_snapshot_number();
        if snapshot_num == self.last_snapshot_num && self.cur_snapshot.is_some() {
            return;
        }
        if self.cur_snapshot.is_some() {
            self.prev_snapshot = self.cur_snapshot.take();
        }
        let snapshot = host.snapshot(snapshot_num).map(|view| Snapshot {
            server_time_ms: view.server_time_ms,
            areamask: view.areamask,
            player_state: *view.player_state,
            entities: view.entities.to_vec(),
            server_command_sequence: view.server_command_sequence,
        });
        let Some(snapshot) = snapshot else {
            self.cur_snapshot = None;
            self.prev_snapshot = None;
            return;
        };
        self.last_snapshot_num = snapshot_num;

        while self.last_server_command_seq < snapshot.server_command_sequence {
            self.last_server_command_seq += 1;
            let _ = host.server_command(self.last_server_command_seq);
        }

        let ps_origin = player_state::origin(&snapshot.player_state);
        let ps_velocity = player_state::velocity(&snapshot.player_state);
        if !self.prediction_valid {
            self.predicted_origin = ps_origin;
            self.predicted_velocity = ps_velocity;
            self.prediction_valid = true;
        } else {
            let error = sub(ps_origin, self.predicted_origin);
            if length(error) > 128.0 {
                self.predicted_origin = ps_origin;
                self.predicted_velocity = ps_velocity;
                self.have_view_angles = false;
            } else {
                self.predicted_origin = ma(self.predicted_origin, 0.35, error);
            }
        }
        self.cur_snapshot = Some(snapshot);
    }

    fn prev_entity(&self, number: i32) -> Option<EntityState> {
        self.prev_snapshot
            .as_ref()?
            .entities
            .iter()
            .find(|e| entity_state::number(e) == number)
            .copied()
    }

    /// Naive prediction: integrate the newest usercmd
    /// once, wish direction from view yaw and move axes,
    /// horizontal velocity eased toward wish velocity, no
    /// collision. The newest command also carries the
    /// freshest view angles, remembered so render frames
    /// with no new command do not judder back to the
    /// snapshot's older angles.
    fn update_prediction(&mut self, host: &mut dyn CgameHost, view_angles: &mut Vec3) {
        let cmd_num = host.current_cmd_number();
        if cmd_num <= self.last_predicted_cmd_num {
            return;
        }
        let Some(cmd) = host.user_cmd(cmd_num) else {
            return;
        };
        self.last_predicted_cmd_num = cmd_num;

        let Some(cur) = &self.cur_snapshot else {
            return;
        };
        let delta_angles = player_state::delta_angles(&cur.player_state);
        for i in 0..3 {
            view_angles[i] = short2angle(cmd.angles[i] + delta_angles[i]);
        }
        self.predicted_view_angles = *view_angles;
        self.have_view_angles = true;

        if self.last_predicted_cmd_time == 0 {
            self.last_predicted_cmd_time = cmd.server_time;
            return;
        }
        let dt = ((cmd.server_time - self.last_predicted_cmd_time) as f32 / 1000.0).clamp(0.0, 0.1);
        self.last_predicted_cmd_time = cmd.server_time;
        if dt <= 0.0 || !self.prediction_valid {
            return;
        }

        let (forward, right) = angle_vectors([0.0, view_angles[YAW], 0.0]);
        let mut wish_dir = [
            forward[0] * cmd.forward as f32 + right[0] * cmd.right as f32,
            forward[1] * cmd.forward as f32 + right[1] * cmd.right as f32,
            0.0,
        ];
        normalize(&mut wish_dir);
        // 320 is the game module's move speed; the shared
        // movement config is the one home for the value.
        let wish_vel = scale(
            wish_dir,
            320.0
                * if cmd.forward != 0 || cmd.right != 0 {
                    1.0
                } else {
                    0.0
                },
        );

        let blend = (10.0 * dt).clamp(0.0, 1.0);
        self.predicted_velocity[0] += (wish_vel[0] - self.predicted_velocity[0]) * blend;
        self.predicted_velocity[1] += (wish_vel[1] - self.predicted_velocity[1]) * blend;
        self.predicted_origin = ma(self.predicted_origin, dt, self.predicted_velocity);
    }

    fn add_player_to_scene(&self, host: &mut dyn CgameHost, state: &EntityState, origin: Vec3) {
        if self.player_lower_model.is_none() {
            return;
        }
        // Face the way the player is looking, yaw only.
        let angles = [0.0, entity_state::angles(state)[YAW], 0.0];

        let mut lower = init_ref_entity(self.player_lower_model, origin, angles);
        lower.frame = PLAYER_LEGS_FRAME;
        lower.old_frame = PLAYER_LEGS_FRAME;
        host.add_ref_entity(&lower);

        if self.player_upper_model.is_none() {
            return;
        }
        let mut upper = init_ref_entity(self.player_upper_model, origin, angles);
        upper.frame = PLAYER_TORSO_FRAME;
        upper.old_frame = PLAYER_TORSO_FRAME;
        position_on_tag(host, &mut upper, &lower, "tag_torso");
        host.add_ref_entity(&upper);

        if self.player_head_model.is_none() {
            return;
        }
        let mut head = init_ref_entity(self.player_head_model, origin, angles);
        head.frame = 0;
        head.old_frame = 0;
        position_on_tag(host, &mut head, &upper, "tag_head");
        host.add_ref_entity(&head);
    }

    fn add_entities_to_scene(&mut self, host: &mut dyn CgameHost, lerp_frac: f32) {
        let Some(cur) = &self.cur_snapshot else {
            return;
        };
        let entities = cur.entities.clone();
        for state in &entities {
            // Interpolate the origin between snapshots. A
            // cube's entityState origin is its displacement
            // from the authored brush position, exactly what
            // the renderer's inline-model transform expects.
            let mut origin = entity_state::origin(state);
            if lerp_frac < 1.0
                && let Some(prev) = self.prev_entity(entity_state::number(state))
            {
                let prev_origin = entity_state::origin(&prev);
                for axis in 0..3 {
                    origin[axis] =
                        prev_origin[axis] + (origin[axis] - prev_origin[axis]) * lerp_frac;
                }
            }

            match entity_state::e_type(state) {
                ET_MOVER => {
                    let model = self.inline_model(host, entity_state::modelindex(state));
                    if model.is_none() {
                        continue;
                    }
                    // Cubes never rotate in this toy.
                    let re = init_ref_entity(model, origin, [0.0; 3]);
                    host.add_ref_entity(&re);
                }
                ET_PLAYER => {
                    // Skip our own body: the camera is inside
                    // its head.
                    if entity_state::number(state) == self.client_num {
                        continue;
                    }
                    self.add_player_to_scene(host, state, origin);
                }
                // Everything else is not part of the toy and
                // is ignored.
                _ => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pic_640(
        &self,
        host: &mut dyn CgameHost,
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
        let scale_x = self.vid_width as f32 / 640.0;
        let scale_y = self.vid_height as f32 / 480.0;
        host.draw_stretch_pic(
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

    fn draw_string_640(&self, host: &mut dyn CgameHost, x: f32, y: f32, text: &str) {
        if self.charset_shader.is_none() {
            return;
        }
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            let ch = byte as i32;
            if ch != ' ' as i32 {
                let row = ch >> 4;
                let col = ch & 15;
                self.draw_pic_640(
                    host,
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

    fn draw_hud(&self, host: &mut dyn CgameHost) {
        host.set_color(Some([1.0; 4]));
        if !self.crosshair_shader.is_none() {
            self.draw_pic_640(
                host,
                320.0 - 12.0,
                240.0 - 12.0,
                24.0,
                24.0,
                0.0,
                0.0,
                1.0,
                1.0,
                self.crosshair_shader,
            );
        }
        self.draw_string_640(host, 16.0, 16.0, HUD_TEXT);
        host.set_color(None);
    }

    fn draw_active_frame(&mut self, host: &mut dyn CgameHost, server_time: i32) {
        self.update_snapshots(host);
        let Some(cur) = &self.cur_snapshot else {
            // No snapshot yet (still connecting): draw
            // nothing rather than a scene from a made-up
            // camera.
            return;
        };
        let cur_time = cur.server_time_ms;
        let areamask = cur.areamask;
        let viewheight = player_state::viewheight(&cur.player_state);
        let snapshot_angles = player_state::viewangles(&cur.player_state);

        let mut view_angles = if self.have_view_angles {
            self.predicted_view_angles
        } else {
            snapshot_angles
        };
        self.update_prediction(host, &mut view_angles);

        let lerp_frac = match &self.prev_snapshot {
            Some(prev) if cur_time > prev.server_time_ms => ((server_time - prev.server_time_ms)
                as f32
                / (cur_time - prev.server_time_ms) as f32)
                .clamp(0.0, 1.0),
            _ => 1.0,
        };

        host.clear_scene();
        self.add_entities_to_scene(host, lerp_frac);

        // tan(fov_y/2) = tan(fov_x/2) * height/width,
        // tan(45) = 1. RAD2DEG(a) is ((a * 180) / pi).
        let fov_y =
            (2.0 * math::atan2_f64(self.vid_height as f64, self.vid_width as f64) as f32 * 180.0)
                / core::f32::consts::PI;
        let mut view_origin = self.predicted_origin;
        view_origin[2] += if viewheight != 0 {
            viewheight
        } else {
            DEFAULT_VIEWHEIGHT
        } as f32;
        let view = SceneView {
            origin: view_origin,
            axis: angles_to_axis(view_angles),
            fov: [90.0, fov_y],
            time_ms: server_time,
            areamask,
        };
        host.render_scene(&view);
        self.draw_hud(host);
    }
}

/// Constructor for the app `ModuleSpec` cgame slot.
pub fn module() -> Box<dyn CgameModule> {
    Box::new(PushcubeCgame::new())
}

impl CgameModule for PushcubeCgame {
    fn dispatch(
        &mut self,
        host: &mut dyn CgameHost,
        call: CgameCall,
    ) -> Result<CgameAnswer, ModuleFault> {
        match call {
            CgameCall::Init {
                server_message_num,
                last_executed_server_command,
                client_num,
            } => {
                self.init(
                    host,
                    server_message_num,
                    last_executed_server_command,
                    client_num,
                )?;
                Ok(CgameAnswer::Done)
            }
            CgameCall::Shutdown => Ok(CgameAnswer::Done),
            CgameCall::ConsoleCommand => Ok(CgameAnswer::ConsoleCommand { handled: false }),
            CgameCall::DrawActiveFrame { server_time_ms, .. } => {
                self.draw_active_frame(host, server_time_ms);
                Ok(CgameAnswer::Done)
            }
            CgameCall::CrosshairPlayer => Ok(CgameAnswer::CrosshairPlayer(-1)),
            CgameCall::LastAttacker => Ok(CgameAnswer::LastAttacker(-1)),
            CgameCall::KeyEvent { .. }
            | CgameCall::MouseEvent { .. }
            | CgameCall::EventHandling { .. } => Ok(CgameAnswer::Done),
        }
    }
}

/// Info_ValueForKey for the well-formed info strings the
/// engine maintains: backslash-separated key/value pairs,
/// key compared case-insensitively (Q_stricmp), empty when
/// absent. Oversize input is the C code's Com_Error, kept
/// as a fault value.
fn info_value_for_key(info: &[u8], key: &[u8]) -> Result<Vec<u8>, ModuleFault> {
    if info.len() >= BIG_INFO_STRING {
        return Err(ModuleFault::fatal("Info_ValueForKey: oversize infostring"));
    }
    let mut rest = if info.first() == Some(&b'\\') {
        &info[1..]
    } else {
        info
    };
    loop {
        let Some(sep) = rest.iter().position(|&b| b == b'\\') else {
            return Ok(Vec::new());
        };
        let (found_key, after_key) = rest.split_at(sep);
        let after_key = &after_key[1..];
        let end = after_key
            .iter()
            .position(|&b| b == b'\\')
            .unwrap_or(after_key.len());
        let (value, after_value) = after_key.split_at(end);
        if found_key.eq_ignore_ascii_case(key) {
            return Ok(value.to_vec());
        }
        if end == after_key.len() {
            return Ok(Vec::new());
        }
        rest = &after_value[1..];
    }
}

fn init_ref_entity(model: ModelHandle, origin: Vec3, angles: Vec3) -> RefEntity {
    RefEntity {
        model,
        origin,
        axis: angles_to_axis(angles),
        old_origin: origin,
        shader_rgba: [255; 4],
        ..RefEntity::default()
    }
}

/// Position a child model part on a named tag of its
/// parent part (upstream CG_PositionEntityOnTag minus
/// animation blending, as in the C module). A missing tag
/// leaves the child at the parent origin; the QVM trap
/// answered a zero orientation in that case, which placed
/// it there too.
fn position_on_tag(
    host: &mut dyn CgameHost,
    child: &mut RefEntity,
    parent: &RefEntity,
    tag_name: &str,
) {
    let Some((tag_origin, tag_axis)) = host.lerp_tag(
        parent.model,
        parent.old_frame,
        parent.frame,
        1.0 - parent.backlerp,
        tag_name,
    ) else {
        return;
    };
    for i in 0..3 {
        child.origin[i] = parent.origin[i]
            + tag_origin[0] * parent.axis[0][i]
            + tag_origin[1] * parent.axis[1][i]
            + tag_origin[2] * parent.axis[2][i];
        child.axis[i][0] = tag_axis[i][0] * parent.axis[0][0]
            + tag_axis[i][1] * parent.axis[1][0]
            + tag_axis[i][2] * parent.axis[2][0];
        child.axis[i][1] = tag_axis[i][0] * parent.axis[0][1]
            + tag_axis[i][1] * parent.axis[1][1]
            + tag_axis[i][2] * parent.axis[2][1];
        child.axis[i][2] = tag_axis[i][0] * parent.axis[0][2]
            + tag_axis[i][1] * parent.axis[1][2]
            + tag_axis[i][2] * parent.axis[2][2];
    }
    child.old_origin = child.origin;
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
    math::sqrt_f32(a[0] * a[0] + a[1] * a[1] + a[2] * a[2])
}

/// VectorNormalize: returns the original length.
fn normalize(v: &mut Vec3) -> f32 {
    let mut len = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len != 0.0 {
        let ilength = 1.0 / math::sqrt_f32(len);
        len *= ilength;
        *v = scale(*v, ilength);
    }
    len
}

fn sin_cos(angle: f32) -> (f32, f32) {
    (
        math::sin_f64(angle as f64) as f32,
        math::cos_f64(angle as f64) as f32,
    )
}

/// q_math.c AngleVectors, forward and right only, float
/// operation order preserved. The angle scale is
/// (M_PI * 2 / 360) folded to f32, which is what q3lcc
/// emits for the C expression.
fn angle_vectors(angles: Vec3) -> (Vec3, Vec3) {
    const DEG2RAD: f32 = core::f32::consts::TAU / 360.0;
    let (sy, cy) = sin_cos(angles[YAW] * DEG2RAD);
    let (sp, cp) = sin_cos(angles[PITCH] * DEG2RAD);
    let (sr, cr) = sin_cos(angles[ROLL] * DEG2RAD);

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
    let (sy, cy) = sin_cos(angles[YAW] * DEG2RAD);
    let (sp, cp) = sin_cos(angles[PITCH] * DEG2RAD);
    let (sr, cr) = sin_cos(angles[ROLL] * DEG2RAD);

    let forward = [cp * cy, cp * sy, -sp];
    let right = [
        -sr * sp * cy + -cr * -sy,
        -sr * sp * sy + -cr * cy,
        -sr * cp,
    ];
    let up = [cr * sp * cy + -sr * -sy, cr * sp * sy + -sr * cy, cr * cp];
    // VectorSubtract(vec3_origin, right): 0.0 - 0.0 is +0.0
    // where negation would give -0.0, and the submitted
    // values differ.
    [
        forward,
        [0.0 - right[0], 0.0 - right[1], 0.0 - right[2]],
        up,
    ]
}

fn short2angle(x: i32) -> f32 {
    x as f32 * (360.0 / 65536.0)
}
