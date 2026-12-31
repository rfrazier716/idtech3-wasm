//! Push-cube, client side: the native proof game of the SDK layer
//! campaign (#127, slice S4 #203), written fresh against
//! `contracts` plus this game's shared side. Behavior reference
//! is the QVM example (`examples/push-cube`,
//! `guest/pushcube-cgame`): snapshot interpolation, naive
//! own-player prediction, scene submission, a small HUD. There
//! is no QVM ui module to port; the shell is the smallest honest
//! one the lifecycle proof needs.
//!
//! One application-lifetime `ClientGame` (verdict V1, #127): the
//! shell phase and the session phase are states of this one
//! object, not separate slots. Boot lands in the shell; Enter
//! there queues the local session (`map pushcube`, which spawns
//! the native server and connects the loopback seat); Escape in
//! session reaches the game as a shell request for the in-game
//! menu, which this shell answers by queueing `disconnect`;
//! disconnect ends the session and returns to the shell with
//! shell state preserved and session state discarded. That
//! transition, done natively, is half of what S4 proves.
//!
//! Capability contexts exercised (the contracts mark them
//! `Caller: proof`): `snapshots` (current, usercmd history,
//! configstring), `assets` (load_world, register_model,
//! register_shader, tag_transform), `scene`, `draw2d`, `input`
//! (is_down, set_catcher, set_cursor_mode), `commands` (queue),
//! `log` (print). Capabilities it has no use for are not called
//! just to touch them; the QVM adapter is their caller.
//!
//! Renderer restart: the host keeps this one instance across a
//! renderer reopen and calls `renderer_restarted`; the game
//! re-registers its shell shaders and, in a session, reloads the
//! world and its session handles. Nothing is re-registered per
//! frame.
//!
//! Assets come from the OpenArena base packs the host mounts
//! under the push-cube overlay (charset, crosshair, sarge player
//! models): the proof is a mod over those assets, as the QVM
//! example was, and ships no assets of its own beyond its map.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use contracts::{
    ClientCtx, ClientGame, ClientQuery, CursorMode, GameFault, KeyCatcher, KeyEvent, Menu,
    ModelHandle, PointerEvent, SceneEntity, SceneView, SessionBeginInfo, SessionCtx,
    SessionEndInfo, SessionFrame, ShaderHandle, ShellCtx, ShellFrame, ShellOutcome, ShellRequest,
    Vec3, Word,
};
use pushcube_shared as shared;
use shared::{entity_word as ew, player_word as pw};

/// Stock key numbers (`keycodes.h`), as `KeyEvent::key` carries.
const K_ENTER: i32 = 13;
const K_ESCAPE: i32 = 27;
/// `KEYCATCH_UI`: the shell holds keys.
const KEYCATCH_UI: i32 = 2;

const PLAYER_LOWER_MODEL: &[u8] = b"models/players/sarge/lower.md3";
const PLAYER_UPPER_MODEL: &[u8] = b"models/players/sarge/upper.md3";
const PLAYER_HEAD_MODEL: &[u8] = b"models/players/sarge/head.md3";
const PLAYER_TORSO_FRAME: i32 = 151;
const PLAYER_LEGS_FRAME: i32 = 171;

/// Which phase the one client game is in. Shell state lives on
/// [`PushCubeClient`] across sessions; session state does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Shell,
    Session,
}

/// Session-only state, built at `session_begin` and discarded at
/// `session_end`: prediction and the previous snapshot's entity
/// origins for interpolation.
#[derive(Clone, Debug)]
struct Session {
    client_num: i32,
    /// The world this session loaded, reloaded on a renderer
    /// restart.
    map_path: String,
    inline_models: [ModelHandle; 64],
    player_lower: ModelHandle,
    player_upper: ModelHandle,
    player_head: ModelHandle,
    crosshair: ShaderHandle,
    predicted_origin: Vec3,
    predicted_velocity: Vec3,
    predicted_angles: Vec3,
    have_angles: bool,
    prediction_valid: bool,
    last_cmd_num: i32,
    last_cmd_time: i32,
    last_snapshot_num: i32,
    last_snapshot_time: i32,
    prev_snapshot_time: i32,
    /// Previous snapshot entity origins by entity number, for
    /// interpolation. Dense and small: the proof has one cube
    /// and a handful of players.
    prev_origins: Vec<(i32, Vec3)>,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            client_num: 0,
            map_path: String::new(),
            inline_models: [ModelHandle(0); 64],
            player_lower: ModelHandle(0),
            player_upper: ModelHandle(0),
            player_head: ModelHandle(0),
            crosshair: ShaderHandle(0),
            predicted_origin: [0.0; 3],
            predicted_velocity: [0.0; 3],
            predicted_angles: [0.0; 3],
            have_angles: false,
            prediction_valid: false,
            last_cmd_num: 0,
            last_cmd_time: 0,
            last_snapshot_num: 0,
            last_snapshot_time: 0,
            prev_snapshot_time: 0,
            prev_origins: Vec::new(),
        }
    }
}

/// The client game. Constructed once for the application lifetime
/// through [`new`], the non-capturing constructor composition
/// registers.
#[derive(Debug, Default)]
pub struct PushCubeClient {
    phase: Phase,
    /// Shell state, preserved across sessions: how many times the
    /// shell has been entered. Drawn on the shell screen, so the
    /// transition scenario can see it survive a session.
    shell_entries: u32,
    charset: ShaderHandle,
    white: ShaderHandle,
    session: Option<Session>,
}

/// The constructor `pushcube-app` registers as
/// `contracts::ClientConstructor`.
pub fn new() -> Box<dyn ClientGame> {
    Box::new(PushCubeClient::default())
}

fn word_i32(words: &[Word], index: usize) -> i32 {
    words.get(index).map(|w| w.as_i32()).unwrap_or(0)
}
fn word_f32(words: &[Word], index: usize) -> f32 {
    words.get(index).map(|w| w.as_f32()).unwrap_or(0.0)
}
fn word_vec3(words: &[Word], index: usize) -> Vec3 {
    [
        word_f32(words, index),
        word_f32(words, index + 1),
        word_f32(words, index + 2),
    ]
}

/// `Info_ValueForKey` for the well-formed info strings the host
/// maintains: backslash-separated key/value pairs.
fn info_value(info: &[u8], key: &[u8]) -> Vec<u8> {
    let mut rest = if info.first() == Some(&b'\\') {
        &info[1..]
    } else {
        info
    };
    loop {
        let Some(sep) = rest.iter().position(|&b| b == b'\\') else {
            return Vec::new();
        };
        let (found, after) = rest.split_at(sep);
        let after = &after[1..];
        let end = after
            .iter()
            .position(|&b| b == b'\\')
            .unwrap_or(after.len());
        if found.eq_ignore_ascii_case(key) {
            return after[..end].to_vec();
        }
        if end == after.len() {
            return Vec::new();
        }
        rest = &after[end + 1..];
    }
}

impl PushCubeClient {
    fn enter_shell(&mut self, ctx: &mut ClientCtx<'_>) {
        self.phase = Phase::Shell;
        self.shell_entries += 1;
        ctx.input().set_catcher(KeyCatcher(KEYCATCH_UI));
        ctx.input().set_cursor_mode(CursorMode::Visible);
    }

    /// Draw text in the 640x480 virtual screen with the charset
    /// atlas, as the QVM cgame HUD did.
    fn draw_text(&self, ctx: &mut ClientCtx<'_>, x: f32, y: f32, text: &str) {
        if self.charset.0 == 0 {
            return;
        }
        let display = ctx.draw2d().display();
        let scale_x = display.width as f32 / 640.0;
        let scale_y = display.height as f32 / 480.0;
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            if byte == b' ' {
                continue;
            }
            let ch = i32::from(byte);
            let (row, col) = ((ch >> 4) as f32, (ch & 15) as f32);
            ctx.draw2d().draw_pic(
                (x + i as f32 * 16.0) * scale_x,
                y * scale_y,
                16.0 * scale_x,
                16.0 * scale_y,
                [
                    col * 0.0625,
                    row * 0.0625,
                    (col + 1.0) * 0.0625,
                    (row + 1.0) * 0.0625,
                ],
                self.charset,
            );
        }
    }

    /// The shell's shaders, registered at init and again after a
    /// renderer restart (the old handles name the old renderer's
    /// table).
    fn register_shell(&mut self, ctx: &mut ClientCtx<'_>) -> Result<(), GameFault> {
        self.charset = ctx.assets().register_shader(b"gfx/2d/bigchars", true)?;
        self.white = ctx.assets().register_shader(b"white", true)?;
        Ok(())
    }

    /// The session's world and handles, at session begin and again
    /// after a renderer restart. Inline models register lazily.
    fn register_session(session: &mut Session, ctx: &mut ClientCtx<'_>) -> Result<(), GameFault> {
        ctx.assets().load_world(session.map_path.as_bytes())?;
        session.inline_models = [ModelHandle(0); 64];
        Self::inline_model(session, ctx, 1);
        session.player_lower = ctx.assets().register_model(PLAYER_LOWER_MODEL);
        session.player_upper = ctx.assets().register_model(PLAYER_UPPER_MODEL);
        session.player_head = ctx.assets().register_model(PLAYER_HEAD_MODEL);
        session.crosshair = ctx.assets().register_shader(b"gfx/2d/crosshaira", true)?;
        Ok(())
    }

    fn draw_shell(&mut self, ctx: &mut ClientCtx<'_>, loading: bool) {
        let display = ctx.draw2d().display();
        ctx.draw2d().set_color(Some([0.08, 0.10, 0.22, 1.0]));
        ctx.draw2d().draw_pic(
            0.0,
            0.0,
            display.width as f32,
            display.height as f32,
            [0.0, 0.0, 1.0, 1.0],
            self.white,
        );
        ctx.draw2d().set_color(Some([1.0, 1.0, 1.0, 1.0]));
        self.draw_text(ctx, 176.0, 160.0, "PUSH CUBE");
        if loading {
            self.draw_text(ctx, 208.0, 240.0, "LOADING");
        } else {
            self.draw_text(ctx, 160.0, 240.0, "PRESS ENTER TO PLAY");
            let entries = format!("SHELL ENTRIES {}", self.shell_entries);
            self.draw_text(ctx, 208.0, 288.0, &entries);
        }
        ctx.draw2d().set_color(None);
    }

    fn inline_model(
        session: &mut Session,
        ctx: &mut ClientCtx<'_>,
        model_index: i32,
    ) -> ModelHandle {
        if model_index < 1 || model_index as usize >= session.inline_models.len() {
            return ModelHandle(0);
        }
        let slot = &mut session.inline_models[model_index as usize];
        if slot.0 == 0 {
            *slot = ctx
                .assets()
                .register_model(format!("*{model_index}").as_bytes());
        }
        *slot
    }

    fn scene_entity(model: ModelHandle, origin: Vec3, angles: Vec3) -> SceneEntity {
        SceneEntity {
            kind: 0,
            model,
            lighting_origin: origin,
            axis: shared::angles_to_axis(angles),
            origin,
            old_origin: origin,
            shader_rgba: [255; 4],
            ..SceneEntity::default()
        }
    }

    fn add_player(session: &Session, ctx: &mut ClientCtx<'_>, origin: Vec3, yaw: f32) {
        if session.player_lower.0 == 0 {
            return;
        }
        let angles = [0.0, yaw, 0.0];
        let mut lower = Self::scene_entity(session.player_lower, origin, angles);
        lower.frame = PLAYER_LEGS_FRAME;
        lower.old_frame = PLAYER_LEGS_FRAME;
        ctx.scene().add_entity(&lower);
        if session.player_upper.0 == 0 {
            return;
        }
        let mut upper = Self::scene_entity(session.player_upper, origin, angles);
        upper.frame = PLAYER_TORSO_FRAME;
        upper.old_frame = PLAYER_TORSO_FRAME;
        Self::position_on_tag(ctx, &mut upper, &lower, b"tag_torso");
        ctx.scene().add_entity(&upper);
        if session.player_head.0 == 0 {
            return;
        }
        let mut head = Self::scene_entity(session.player_head, origin, angles);
        Self::position_on_tag(ctx, &mut head, &upper, b"tag_head");
        ctx.scene().add_entity(&head);
    }

    fn position_on_tag(
        ctx: &mut ClientCtx<'_>,
        child: &mut SceneEntity,
        parent: &SceneEntity,
        tag: &[u8],
    ) {
        let Some((axis, origin)) = ctx.assets().tag_transform(
            parent.model,
            parent.old_frame,
            parent.frame,
            1.0 - parent.back_lerp,
            tag,
        ) else {
            return;
        };
        for i in 0..3 {
            child.origin[i] = parent.origin[i]
                + origin[0] * parent.axis[0][i]
                + origin[1] * parent.axis[1][i]
                + origin[2] * parent.axis[2][i];
            for j in 0..3 {
                child.axis[i][j] = axis[i][0] * parent.axis[0][j]
                    + axis[i][1] * parent.axis[1][j]
                    + axis[i][2] * parent.axis[2][j];
            }
        }
        child.old_origin = child.origin;
        child.lighting_origin = child.origin;
    }
}

impl ClientGame for PushCubeClient {
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.session = None;
        self.register_shell(ctx.client())?;
        self.enter_shell(ctx.client());
        ctx.client().log().print(b"pushcube client: shell\n");
        Ok(())
    }

    fn shell_frame(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        frame: ShellFrame,
    ) -> Result<ShellOutcome, GameFault> {
        // Enter is also polled here: key events route through the
        // host's bindings first, and a shell that only listens
        // for the event can miss a press the binding consumed.
        if self.phase == Phase::Shell
            && frame.loading.is_none()
            && ctx.client().input().is_down(K_ENTER)
        {
            self.start_session(ctx.client());
        }
        self.draw_shell(ctx.client(), frame.loading.is_some());
        Ok(ShellOutcome { fullscreen: true })
    }

    fn session_begin(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        self.phase = Phase::Session;
        let serverinfo = ctx.snapshots().configstring(shared::CS_SERVERINFO).to_vec();
        let mapname = info_value(&serverinfo, b"mapname");
        let mapname = if mapname.is_empty() {
            String::from(shared::MAP_NAME)
        } else {
            String::from_utf8_lossy(&mapname).into_owned()
        };
        let map_path = format!("maps/{mapname}.bsp");
        let mut session = Session {
            client_num: info.client_num,
            map_path: map_path.clone(),
            ..Session::default()
        };
        Self::register_session(&mut session, ctx.client())?;
        self.session = Some(session);
        ctx.client().input().set_catcher(KeyCatcher(0));
        ctx.client().input().set_cursor_mode(CursorMode::Locked);
        ctx.client().log().print(
            format!(
                "pushcube client: session on {map_path}, client {}\n",
                info.client_num
            )
            .as_bytes(),
        );
        Ok(())
    }

    fn session_frame(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        frame: SessionFrame,
    ) -> Result<(), GameFault> {
        let Some(snapshot) = ctx.snapshots().current() else {
            return Ok(());
        };
        // Copy what the frame needs out of the borrowed view
        // before borrowing capabilities mutably.
        let snap_number = snapshot.number;
        let snap_time = snapshot.server_time_ms;
        let player_words: Vec<Word> = snapshot.player.to_vec();
        let entities: Vec<Vec<Word>> = snapshot.entities.iter().map(|e| e.to_vec()).collect();
        let mut areamask = [0u8; 32];
        let mask_len = snapshot.areamask.len().min(32);
        areamask[..mask_len].copy_from_slice(&snapshot.areamask[..mask_len]);

        let Some(session) = &mut self.session else {
            return Ok(());
        };

        // Snapshot tracking for interpolation, and prediction
        // ground truth blending (snap past 128 units: spawn).
        if snap_number != session.last_snapshot_num {
            session.prev_origins = entities
                .iter()
                .map(|e| (word_i32(e, ew::NUMBER), word_vec3(e, ew::ORIGIN)))
                .collect();
            session.prev_snapshot_time = session.last_snapshot_time;
            session.last_snapshot_num = snap_number;
            session.last_snapshot_time = snap_time;
            let truth = word_vec3(&player_words, pw::ORIGIN);
            if !session.prediction_valid
                || shared::length(shared::sub(truth, session.predicted_origin)) > 128.0
            {
                session.predicted_origin = truth;
                session.predicted_velocity = word_vec3(&player_words, pw::VELOCITY);
                session.prediction_valid = true;
                session.have_angles = false;
            } else {
                let error = shared::sub(truth, session.predicted_origin);
                session.predicted_origin = shared::ma(session.predicted_origin, 0.35, error);
            }
        }

        // Prediction from the newest usercmd in history, with the
        // shared velocity step and no collision.
        let mut view_angles = if session.have_angles {
            session.predicted_angles
        } else {
            word_vec3(&player_words, pw::VIEW_ANGLES)
        };
        let cmd_number = ctx.snapshots().current_cmd_number();
        if cmd_number > session.last_cmd_num
            && let Some(cmd) = ctx.snapshots().usercmd(cmd_number)
        {
            session.last_cmd_num = cmd_number;
            for i in 0..3 {
                view_angles[i] = shared::short2angle(
                    cmd.angles[i] + word_i32(&player_words, pw::DELTA_ANGLES + i),
                );
            }
            session.predicted_angles = view_angles;
            session.have_angles = true;
            if session.last_cmd_time != 0 && session.prediction_valid {
                let dt =
                    ((cmd.server_time - session.last_cmd_time) as f32 / 1000.0).clamp(0.0, 0.1);
                if dt > 0.0 {
                    let on_ground =
                        word_i32(&player_words, pw::GROUND_ENTITY_NUM) != shared::ENTITYNUM_NONE;
                    session.predicted_velocity = shared::accelerate(
                        session.predicted_velocity,
                        on_ground,
                        view_angles[1],
                        i32::from(cmd.forward),
                        i32::from(cmd.right),
                        dt,
                    );
                    session.predicted_origin =
                        shared::ma(session.predicted_origin, dt, session.predicted_velocity);
                }
            }
            session.last_cmd_time = cmd.server_time;
        }

        let lerp = if session.last_snapshot_time > session.prev_snapshot_time
            && session.prev_snapshot_time != 0
        {
            ((frame.server_time_ms - session.prev_snapshot_time) as f32
                / (session.last_snapshot_time - session.prev_snapshot_time) as f32)
                .clamp(0.0, 1.0)
        } else {
            1.0
        };

        let client = ctx.client();
        client.scene().clear();
        for entity in &entities {
            let number = word_i32(entity, ew::NUMBER);
            let mut origin = word_vec3(entity, ew::ORIGIN);
            if lerp < 1.0
                && let Some((_, prev)) = session.prev_origins.iter().find(|(n, _)| *n == number)
            {
                for axis in 0..3 {
                    origin[axis] = prev[axis] + (origin[axis] - prev[axis]) * lerp;
                }
            }
            match word_i32(entity, ew::E_TYPE) {
                shared::ET_MOVER => {
                    let model =
                        Self::inline_model(session, client, word_i32(entity, ew::MODEL_INDEX));
                    if model.0 != 0 {
                        let re = Self::scene_entity(model, origin, [0.0; 3]);
                        client.scene().add_entity(&re);
                    }
                }
                shared::ET_PLAYER if number != session.client_num => {
                    let yaw = word_f32(entity, ew::ANGLES + 1);
                    // Borrow split: add_player needs &self and
                    // the session; both are plain reads here.
                    let session_ref = &*session;
                    Self::add_player(session_ref, client, origin, yaw);
                }
                _ => {}
            }
        }

        let display = client.draw2d().display();
        let mut view_origin = session.predicted_origin;
        let view_height = word_i32(&player_words, pw::VIEW_HEIGHT);
        view_origin[2] += if view_height != 0 {
            view_height
        } else {
            shared::VIEW_HEIGHT
        } as f32;
        let fov_y = (2.0 * shared::atan2f(display.height as f32, display.width as f32) * 180.0)
            / core::f32::consts::PI;
        let view = SceneView {
            x: 0,
            y: 0,
            width: display.width,
            height: display.height,
            fov_x: 90.0,
            fov_y,
            view_origin,
            view_axis: shared::angles_to_axis(view_angles),
            time_ms: frame.server_time_ms,
            flags: 0,
            areamask,
            text: [[0; 32]; 8],
        };
        client.scene().render(&view)?;

        // HUD: crosshair and title, as the QVM cgame drew.
        client.draw2d().set_color(Some([1.0, 1.0, 1.0, 1.0]));
        if session.crosshair.0 != 0 {
            let scale_x = display.width as f32 / 640.0;
            let scale_y = display.height as f32 / 480.0;
            client.draw2d().draw_pic(
                (320.0 - 12.0) * scale_x,
                (240.0 - 12.0) * scale_y,
                24.0 * scale_x,
                24.0 * scale_y,
                [0.0, 0.0, 1.0, 1.0],
                session.crosshair,
            );
        }
        self.draw_text(client, 16.0, 16.0, "PUSH THE CUBE");
        client.draw2d().set_color(None);
        Ok(())
    }

    fn session_end(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        _info: SessionEndInfo,
    ) -> Result<(), GameFault> {
        // Shell state is preserved; session state is discarded
        // whole, as the contract requires.
        self.session = None;
        self.enter_shell(ctx.client());
        ctx.client().log().print(
            format!(
                "pushcube client: shell (session ended, entries {})\n",
                self.shell_entries
            )
            .as_bytes(),
        );
        Ok(())
    }

    fn key_event(&mut self, ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault> {
        match (self.phase, event.key, event.down) {
            (Phase::Shell, K_ENTER, true) => self.start_session(ctx),
            (Phase::Session, K_ESCAPE, true) => {
                ctx.commands().queue(b"disconnect");
            }
            _ => {}
        }
        Ok(())
    }

    fn pointer_event(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _event: PointerEvent,
    ) -> Result<(), GameFault> {
        // The host stamps view angles into usercmds from its own
        // input state; prediction reads them back from history.
        Ok(())
    }

    fn console_command(&mut self, _ctx: &mut ClientCtx<'_>) -> Result<bool, GameFault> {
        Ok(false)
    }

    fn shell_request(
        &mut self,
        ctx: &mut ShellCtx<'_>,
        request: ShellRequest,
    ) -> Result<(), GameFault> {
        let ShellRequest::SetActiveMenu(menu) = request;
        match menu {
            Menu::InGame if self.phase == Phase::Session => {
                // Escape in session: this shell has no in-game
                // menu, so leaving to the shell is the answer.
                ctx.client().commands().queue(b"disconnect");
            }
            Menu::Main if self.phase == Phase::Shell => {
                ctx.client().input().set_catcher(KeyCatcher(KEYCATCH_UI));
                ctx.client().input().set_cursor_mode(CursorMode::Visible);
            }
            _ => {}
        }
        Ok(())
    }

    fn renderer_restarted(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        // The same instance, shell state and session kept: only
        // renderer handles are renewed.
        self.register_shell(ctx.client())?;
        if let Some(session) = self.session.as_mut() {
            Self::register_session(session, ctx.client())?;
        }
        ctx.client()
            .log()
            .print(b"pushcube client: renderer restarted\n");
        Ok(())
    }

    fn shutdown(&mut self, _ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.session = None;
        Ok(())
    }

    fn query(
        &mut self,
        _ctx: &mut ClientCtx<'_>,
        _query: ClientQuery,
    ) -> Result<Option<i32>, GameFault> {
        Ok(None)
    }
}

impl PushCubeClient {
    /// Queue the local session. `sv_pure 0` because pure checks
    /// compare QVM checksums and this game has no QVMs; the map
    /// command spawns the native server and connects the
    /// loopback seat. Guarded so a held Enter queues once: the
    /// phase flips when the session begins, and the shell frame
    /// poll would otherwise queue every frame until then.
    fn start_session(&mut self, ctx: &mut ClientCtx<'_>) {
        if self.phase != Phase::Shell {
            return;
        }
        self.phase = Phase::Session;
        ctx.commands()
            .queue(format!("set sv_pure 0; map {}", shared::MAP_NAME).as_bytes());
        ctx.log().print(b"pushcube client: entering session\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn info_value_reads_mapname() {
        let info = b"\\mapname\\pushcube\\sv_maxclients\\8";
        assert_eq!(info_value(info, b"mapname"), b"pushcube".to_vec());
        assert!(info_value(info, b"missing").is_empty());
    }
}
