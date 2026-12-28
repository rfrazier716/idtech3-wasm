//! Target-range cgame module: draws what the server tests.
//!
//! Every dummy's hit boxes are posed by
//! [`range_shared::dummy_hit_boxes`] from the entity state the
//! snapshot carried and the render time, the function the game
//! links them with, and drawn as translucent `add_poly` boxes
//! colored by part. Each hull is drawn separately as an outline
//! decoded from `s.solid`, the shape clients predict against,
//! so the empty hull corners and the head leaning out of the
//! hull are both visible. Crates are drawn solid from their
//! `s.solid`. The HUD names the weapon in hand and the part the
//! last shot hit, from the server's `rangehit` command.
//!
//! No prediction: the view follows the snapshot player state,
//! interpolated, with view angles from the newest command. The
//! range is a local listen server, and movement blocking must
//! be what the server decided, not a guess.
//!
//! S3 scaffold: scene, boxes, hulls, and crates are real; the
//! hit feedback display is `todo!()`, reached only when the game
//! sends `rangehit`, which only its (also stubbed) fire path
//! does.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use cgame_api::sdk_types::{HitBox, PartId, Quat, entity_state, player_state};
use cgame_api::{
    CgameAnswer, CgameCall, CgameHost, CgameModule, EntityState, ModuleFault, PlayerState,
    SceneView, ShaderHandle, Vec3, math,
};
use range_shared::{
    BOX_EDGES, BOX_FACES, DEFAULT_VIEWHEIGHT, ET_CRATE, ET_DUMMY, ET_PLAYER, FEEDBACK_COMMAND,
    Feedback, PART_CHEST, PART_HEAD, PART_LEFT_ARM, PART_PELVIS, PART_RIGHT_ARM, Weapon,
    box_corners, decode_solid,
};

/// The shader the boxes are drawn with. `white` is the stock
/// vertex-colored, alpha-blended shader cgame uses for
/// untextured polys.
pub const POLY_SHADER: &str = "white";
pub const CROSSHAIR_SHADER: &str = "gfx/2d/crosshaira";
pub const CHARSET_SHADER: &str = "gfx/2d/bigchars";
/// How long the HUD names the last part hit, and how long the
/// hit box flashes.
pub const FEEDBACK_MS: i32 = 1500;
/// Half width of a hull outline edge, units.
pub const OUTLINE_HALF_WIDTH: f32 = 0.5;

/// Fill color of a part's box: head red, torso orange, arms
/// yellow, lower body blue. Translucent so the hull outline and
/// the world show through.
pub fn part_color(part: PartId) -> [u8; 4] {
    match part {
        PART_HEAD => [255, 48, 48, 110],
        PART_CHEST | PART_PELVIS => [255, 150, 40, 90],
        PART_LEFT_ARM | PART_RIGHT_ARM => [255, 230, 60, 90],
        _ => [70, 140, 255, 90],
    }
}
pub const HULL_COLOR: [u8; 4] = [60, 255, 90, 255];
pub const CRATE_COLOR: [u8; 4] = [150, 100, 50, 255];
pub const FLASH_COLOR: [u8; 4] = [255, 255, 255, 200];

/// The boxes cgame draws for a dummy at `time_ms`, relative to
/// its origin: exactly the shared derivation. A separate entry
/// point so the game/cgame equality test names the cgame path.
pub fn dummy_boxes(state: &EntityState, time_ms: i32, out: &mut Vec<HitBox>) {
    range_shared::dummy_hit_boxes(state, time_ms, out);
}

struct Snapshot {
    server_time_ms: i32,
    areamask: [u8; 32],
    player_state: PlayerState,
    entities: Vec<EntityState>,
    server_command_sequence: i32,
}

/// The last shot's result, for the HUD and the box flash.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShownFeedback {
    feedback: Feedback,
    since_ms: i32,
}

pub struct RangeCgame {
    client_num: i32,
    vid_width: i32,
    vid_height: i32,
    poly_shader: ShaderHandle,
    crosshair_shader: ShaderHandle,
    charset_shader: ShaderHandle,
    cur: Option<Snapshot>,
    prev: Option<Snapshot>,
    last_snapshot_num: i32,
    last_server_command_seq: i32,
    view_angles: Vec3,
    have_view_angles: bool,
    last_cmd_num: i32,
    /// Every result of the last shot (a piercing shot has several).
    feedback: Vec<ShownFeedback>,
    /// Reused per-frame buffers.
    boxes: Vec<HitBox>,
    verts: Vec<(Vec3, [f32; 2], [u8; 4])>,
}

impl Default for RangeCgame {
    fn default() -> Self {
        Self::new()
    }
}

impl RangeCgame {
    pub fn new() -> Self {
        Self {
            client_num: 0,
            vid_width: 640,
            vid_height: 480,
            poly_shader: ShaderHandle::default(),
            crosshair_shader: ShaderHandle::default(),
            charset_shader: ShaderHandle::default(),
            cur: None,
            prev: None,
            last_snapshot_num: 0,
            last_server_command_seq: 0,
            view_angles: [0.0; 3],
            have_view_angles: false,
            last_cmd_num: 0,
            feedback: Vec::new(),
            boxes: Vec::new(),
            verts: Vec::new(),
        }
    }

    fn init(
        &mut self,
        host: &mut dyn CgameHost,
        server_message_num: i32,
        server_command_sequence: i32,
        client_num: i32,
    ) -> Result<(), ModuleFault> {
        *self = Self::new();
        self.client_num = client_num;
        self.last_snapshot_num = server_message_num;
        self.last_server_command_seq = server_command_sequence;
        let (width, height, _) = host.gl_config();
        self.vid_width = width.max(1);
        self.vid_height = height.max(1);
        let serverinfo = host.configstring(range_shared::CS_SERVERINFO);
        let mapname = info_value(&serverinfo, "mapname");
        let map_path: String = alloc::format!("maps/{mapname}.bsp");
        host.load_map(&map_path);
        self.poly_shader = host.register_shader(POLY_SHADER);
        self.crosshair_shader = host.register_shader(CROSSHAIR_SHADER);
        self.charset_shader = host.register_shader(CHARSET_SHADER);
        host.print(&alloc::format!(
            "range cgame: initialized for {map_path}, client {client_num}\n"
        ));
        Ok(())
    }

    fn update_snapshots(&mut self, host: &mut dyn CgameHost, render_time: i32) {
        let (number, _) = host.current_snapshot_number();
        if number == self.last_snapshot_num && self.cur.is_some() {
            return;
        }
        let Some(snapshot) = host.snapshot(number).map(|view| Snapshot {
            server_time_ms: view.server_time_ms,
            areamask: view.areamask,
            player_state: *view.player_state,
            entities: view.entities.to_vec(),
            server_command_sequence: view.server_command_sequence,
        }) else {
            return;
        };
        self.last_snapshot_num = number;
        while self.last_server_command_seq < snapshot.server_command_sequence {
            self.last_server_command_seq += 1;
            if let Some(text) = host.server_command(self.last_server_command_seq)
                && text.starts_with(FEEDBACK_COMMAND)
                && let Some(feedback) = Feedback::parse(&text)
            {
                self.show_feedback(feedback, render_time);
            }
        }
        self.prev = self.cur.take();
        self.cur = Some(snapshot);
    }

    /// Remember a shot result for the HUD line and the flash.
    fn show_feedback(&mut self, feedback: Feedback, now_ms: i32) {
        if self
            .feedback
            .last()
            .is_none_or(|last| last.since_ms != now_ms)
        {
            self.feedback.clear();
        }
        self.feedback.push(ShownFeedback {
            feedback,
            since_ms: now_ms,
        });
    }

    fn lerp_frac(&self, render_time: i32) -> f32 {
        match (&self.prev, &self.cur) {
            (Some(prev), Some(cur)) if cur.server_time_ms > prev.server_time_ms => {
                ((render_time - prev.server_time_ms) as f32
                    / (cur.server_time_ms - prev.server_time_ms) as f32)
                    .clamp(0.0, 1.0)
            }
            _ => 1.0,
        }
    }

    fn prev_entity(&self, number: i32) -> Option<&EntityState> {
        self.prev
            .as_ref()?
            .entities
            .iter()
            .find(|e| entity_state::number(e) == number)
    }

    fn update_view_angles(&mut self, host: &mut dyn CgameHost) {
        let Some(cur) = &self.cur else { return };
        let cmd_num = host.current_cmd_number();
        if cmd_num == self.last_cmd_num && self.have_view_angles {
            return;
        }
        let Some(cmd) = host.user_cmd(cmd_num) else {
            return;
        };
        self.last_cmd_num = cmd_num;
        let delta = player_state::delta_angles(&cur.player_state);
        for i in 0..3 {
            self.view_angles[i] = (cmd.angles[i] + delta[i]) as f32 * (360.0 / 65536.0);
        }
        self.have_view_angles = true;
    }

    fn push_quad(&mut self, quad: [Vec3; 4], color: [u8; 4]) {
        self.verts.clear();
        for (i, p) in quad.iter().enumerate() {
            let st = [(i & 1) as f32, (i >> 1) as f32];
            self.verts.push((*p, st, color));
        }
    }

    fn draw_box(&mut self, host: &mut dyn CgameHost, corners: &[Vec3; 8], color: [u8; 4]) {
        for face in &BOX_FACES {
            let quad = face.map(|c| corners[c]);
            self.push_quad(quad, color);
            host.add_poly(self.poly_shader, &self.verts);
        }
    }

    /// An axis-aligned box drawn as its twelve edges, each a
    /// thin cross of two quads so it reads from any side.
    fn draw_outline(&mut self, host: &mut dyn CgameHost, mins: Vec3, maxs: Vec3, color: [u8; 4]) {
        let center = mid(mins, maxs);
        let half = [
            (maxs[0] - mins[0]) * 0.5,
            (maxs[1] - mins[1]) * 0.5,
            (maxs[2] - mins[2]) * 0.5,
        ];
        let corners = box_corners(center, Quat::IDENTITY, half);
        for [a, b] in BOX_EDGES {
            let (p, q) = (corners[a], corners[b]);
            let along = (0..3).find(|&i| p[i] != q[i]).unwrap_or(0);
            for across in (0..3).filter(|&i| i != along) {
                let mut off = [0.0; 3];
                off[across] = OUTLINE_HALF_WIDTH;
                let quad = [sub(p, off), add(p, off), sub(q, off), add(q, off)];
                self.push_quad([quad[0], quad[1], quad[3], quad[2]], color);
                host.add_poly(self.poly_shader, &self.verts);
            }
        }
    }

    fn add_entities(&mut self, host: &mut dyn CgameHost, render_time: i32) {
        let lerp = self.lerp_frac(render_time);
        let Some(cur) = self.cur.take() else { return };
        for state in &cur.entities {
            let number = entity_state::number(state);
            let mut origin = entity_state::origin(state);
            if lerp < 1.0
                && let Some(prev) = self.prev_entity(number)
            {
                let from = entity_state::origin(prev);
                for a in 0..3 {
                    origin[a] = from[a] + (origin[a] - from[a]) * lerp;
                }
            }
            let hull = decode_solid(entity_state::solid(state));
            match entity_state::e_type(state) {
                ET_DUMMY => {
                    let mut boxes = core::mem::take(&mut self.boxes);
                    dummy_boxes(state, render_time, &mut boxes);
                    for b in &boxes {
                        let corners = box_corners(add(origin, b.center), b.rotation, b.half);
                        self.draw_box(host, &corners, part_color(b.part));
                    }
                    self.boxes = boxes;
                    if let Some((mins, maxs)) = hull {
                        self.draw_outline(host, add(origin, mins), add(origin, maxs), HULL_COLOR);
                    }
                }
                ET_CRATE => {
                    if let Some((mins, maxs)) = hull {
                        let center = add(origin, mid(mins, maxs));
                        let half = [
                            maxs[0] - mid(mins, maxs)[0],
                            maxs[1] - mid(mins, maxs)[1],
                            maxs[2] - mid(mins, maxs)[2],
                        ];
                        let corners = box_corners(center, Quat::IDENTITY, half);
                        self.draw_box(host, &corners, CRATE_COLOR);
                    }
                }
                ET_PLAYER if number != self.client_num => {
                    if let Some((mins, maxs)) = hull {
                        self.draw_outline(host, add(origin, mins), add(origin, maxs), HULL_COLOR);
                    }
                }
                _ => {}
            }
        }
        self.cur = Some(cur);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_pic(
        &self,
        host: &mut dyn CgameHost,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        st: [f32; 4],
        shader: ShaderHandle,
    ) {
        let sx = self.vid_width as f32 / 640.0;
        let sy = self.vid_height as f32 / 480.0;
        host.draw_stretch_pic(
            x * sx,
            y * sy,
            w * sx,
            h * sy,
            st[0],
            st[1],
            st[2],
            st[3],
            shader,
        );
    }

    fn draw_text(&self, host: &mut dyn CgameHost, x: f32, y: f32, size: f32, text: &str) {
        if self.charset_shader.is_none() {
            return;
        }
        for (i, byte) in text.bytes().enumerate() {
            if byte == b' ' {
                continue;
            }
            let (row, col) = ((byte >> 4) as f32, (byte & 15) as f32);
            self.draw_pic(
                host,
                x + i as f32 * size,
                y,
                size,
                size,
                [
                    col * 0.0625,
                    row * 0.0625,
                    (col + 1.0) * 0.0625,
                    (row + 1.0) * 0.0625,
                ],
                self.charset_shader,
            );
        }
    }

    fn draw_hud(&self, host: &mut dyn CgameHost, weapon: Weapon, now_ms: i32) {
        host.set_color(Some([1.0; 4]));
        if !self.crosshair_shader.is_none() {
            self.draw_pic(
                host,
                308.0,
                228.0,
                24.0,
                24.0,
                [0.0, 0.0, 1.0, 1.0],
                self.crosshair_shader,
            );
        }
        self.draw_text(host, 16.0, 16.0, 12.0, weapon.name());
        for (row, shown) in self.feedback.iter().enumerate() {
            if now_ms - shown.since_ms >= FEEDBACK_MS {
                continue;
            }
            let line = match shown.feedback {
                Feedback::Hit {
                    part,
                    damage,
                    health,
                    ..
                } => alloc::format!(
                    "HIT {} -{damage} HP {health}",
                    range_shared::part_name(part).to_ascii_uppercase()
                ),
                Feedback::Crate { .. } => String::from("CRATE (NO HIT BOXES)"),
                Feedback::Miss => String::from("MISS"),
            };
            self.draw_text(host, 16.0, 36.0 + 14.0 * row as f32, 12.0, &line);
        }
        host.set_color(None);
    }

    fn draw_active_frame(&mut self, host: &mut dyn CgameHost, render_time: i32) {
        self.update_snapshots(host, render_time);
        self.update_view_angles(host);
        let Some(cur) = &self.cur else { return };
        let lerp = self.lerp_frac(render_time);
        let mut eye = player_state::origin(&cur.player_state);
        if let Some(prev) = &self.prev {
            let from = player_state::origin(&prev.player_state);
            for a in 0..3 {
                eye[a] = from[a] + (eye[a] - from[a]) * lerp;
            }
        }
        let viewheight = player_state::viewheight(&cur.player_state);
        eye[2] += if viewheight != 0 {
            viewheight
        } else {
            DEFAULT_VIEWHEIGHT
        } as f32;
        let angles = if self.have_view_angles {
            self.view_angles
        } else {
            player_state::viewangles(&cur.player_state)
        };
        let weapon = Weapon::from_word(player_state::weapon(&cur.player_state));
        let areamask = cur.areamask;

        host.clear_scene();
        self.add_entities(host, render_time);
        let fov_y =
            2.0 * math::atan2_f64(self.vid_height as f64, self.vid_width as f64) as f32 * 180.0
                / core::f32::consts::PI;
        let (forward, right, up) = math::angle_vectors(angles);
        host.render_scene(&SceneView {
            origin: eye,
            axis: [
                forward,
                [0.0 - right[0], 0.0 - right[1], 0.0 - right[2]],
                up,
            ],
            fov: [90.0, fov_y],
            time_ms: render_time,
            areamask,
        });
        self.draw_hud(host, weapon, render_time);
    }
}

/// Constructor for the app `ModuleSpec` cgame slot.
pub fn module() -> Box<dyn CgameModule> {
    Box::new(RangeCgame::new())
}

impl CgameModule for RangeCgame {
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

/// Info_ValueForKey over the engine's well-formed info string.
fn info_value<'a>(info: &'a str, key: &str) -> &'a str {
    let mut parts = info.trim_start_matches('\\').split('\\');
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k.eq_ignore_ascii_case(key) {
            return v;
        }
    }
    ""
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn mid(a: Vec3, b: Vec3) -> Vec3 {
    [
        (a[0] + b[0]) * 0.5,
        (a[1] + b[1]) * 0.5,
        (a[2] + b[2]) * 0.5,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_value_reads_mapname() {
        assert_eq!(
            info_value("\\mapname\\range\\sv_fps\\20", "mapname"),
            "range"
        );
        assert_eq!(info_value("\\a\\b", "mapname"), "");
    }

    #[test]
    fn every_part_has_a_translucent_color_distinct_from_the_hull() {
        for rig in &range_shared::RIG {
            let c = part_color(rig.part);
            assert!(c[3] < 255);
            assert_ne!(c, HULL_COLOR);
        }
    }
}
