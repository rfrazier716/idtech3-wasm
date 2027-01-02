//! Sandbox, client side. One application-lifetime `ClientGame`:
//! a menu shell that starts a local session on the range map, and
//! a session that draws the world from the player's spawn point.
//! Escape in the session ends it and returns to the menu.
//!
//! Every frame the client clears the scene, submits what it wants
//! drawn, and renders from a camera. The renderer holds no list of
//! objects between frames. The client sends the player's keys and
//! mouse to the server as usercmds and draws what the server
//! answers with; there is no prediction yet, so the view is always
//! one round trip behind the hands. After the scene it draws a
//! crosshair and a readout of the player state through the `ui`
//! SDK crate, and it plays a cue when a snapshot shows the player
//! leave or meet the floor. Written against `contracts`, the `ui`
//! SDK and this game's shared side (guardrails `game sides`).
//!
//! All assets come from this game's own pack: the map, the
//! generated font atlas (`gfx/2d/bigchars`, the name the engine
//! also draws its console from), the crosshair and the movement
//! cues. No other game's content is referenced.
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
    SoundHandle, Vec3, Word,
};
use sandbox_shared as shared;
use shared::mover_wire;
use shared::{entity_word as ew, player_word as pw};
use ui::{Align, Anchor, Canvas, GridFont, Rect, Shadow, TextStyle};

mod cues;
mod timer;
use cues::{Cue, Feet, Teleports};

/// Stock key numbers (`keycodes.h`), as `KeyEvent::key` carries.
const K_ENTER: i32 = 13;
const K_C: i32 = 99;
const K_ESCAPE: i32 = 27;
const K_MOUSE1: i32 = 178;
/// `KEYCATCH_UI`: the shell holds keys.
const KEYCATCH_UI: i32 = 2;
/// `CHAN_LOCAL_SOUND`: the channel stock cgame plays a sound on
/// when it belongs to the listener rather than to a place.
const CHAN_LOCAL_SOUND: i32 = 6;

// ANCHOR: bindings
/// The keys the game binds at startup. The host has no default
/// bindings for a game that ships no `default.cfg`, and the
/// bindings are ordinary console commands, so the client queues
/// them through the same command surface it uses for `map`.
const BINDINGS: &str = "bind w +forward; bind s +back; bind a +moveleft; \
                        bind d +moveright; bind SPACE +moveup; bind c +movedown";
// ANCHOR_END: bindings

/// Which phase the one client game is in. Shell state lives on
/// [`SandboxClient`] across sessions; session state does not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Shell,
    Session,
}

/// Session-only state, built at `session_begin` and discarded at
/// `session_end`.
#[derive(Clone, Debug, Default)]
struct Session {
    /// The world this session loaded, reloaded on a renderer
    /// restart.
    map_path: String,
    /// What the last snapshot said about the player's feet, so the
    /// next one can be compared with it.
    feet: Feet,
    /// The same for the server's teleport flag.
    teleports: Teleports,
    /// The renderer's handle for each of the map's inline models
    /// (`*1`, `*2`, ...), registered the first time a mover that
    /// uses one is seen. Index 0 is never used: model 0 is the world.
    inline_models: Vec<ModelHandle>,
}

/// The client game. Constructed once for the application lifetime
/// through [`new`], the non-capturing constructor composition
/// registers.
#[derive(Debug, Default)]
pub struct SandboxClient {
    phase: Phase,
    /// Shell state, preserved across sessions: how many times the
    /// menu has been entered.
    shell_entries: u32,
    font: ShaderHandle,
    white: ShaderHandle,
    crosshair: ShaderHandle,
    jump: SoundHandle,
    land: SoundHandle,
    teleport: SoundHandle,
    session: Option<Session>,
}

/// The constructor `sandbox-app` registers as
/// `contracts::ClientConstructor`.
pub fn new() -> Box<dyn ClientGame> {
    Box::new(SandboxClient::default())
}

fn word_i32(words: &[Word], index: usize) -> i32 {
    words.get(index).map(|w| w.as_i32()).unwrap_or(0)
}
/// A time in milliseconds the server published in two words.
fn read_time(words: &[Word], first: usize) -> i32 {
    shared::timer::join(word_i32(words, first), word_i32(words, first + 1))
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
fn info_value(info: &[u8], key: &[u8]) -> Option<String> {
    let mut parts = info.split(|&b| b == b'\\').skip(1);
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k.eq_ignore_ascii_case(key) {
            return Some(String::from_utf8_lossy(v).into_owned());
        }
    }
    None
}

impl SandboxClient {
    // ANCHOR: inline_model
    /// The renderer's handle for inline model `index`, registering
    /// it on first use. `None` for model 0 (the world itself) or an
    /// index no map has.
    fn inline_model(
        session: &mut Session,
        ctx: &mut ClientCtx<'_>,
        index: i32,
    ) -> Option<ModelHandle> {
        if !(1..256).contains(&index) {
            return None;
        }
        let slot = index as usize;
        if session.inline_models.len() <= slot {
            session.inline_models.resize(slot + 1, ModelHandle(0));
        }
        if session.inline_models[slot].0 == 0 {
            session.inline_models[slot] =
                ctx.assets().register_model(format!("*{index}").as_bytes());
        }
        Some(session.inline_models[slot]).filter(|m| m.0 != 0)
    }
    // ANCHOR_END: inline_model

    fn enter_shell(&mut self, ctx: &mut ClientCtx<'_>) {
        self.phase = Phase::Shell;
        self.shell_entries += 1;
        ctx.input().set_catcher(KeyCatcher(KEYCATCH_UI));
        ctx.input().set_cursor_mode(CursorMode::Visible);
    }

    /// Draw text on the 640x480 virtual screen with the font
    /// atlas: 16x16 cells, cell index = ASCII code.
    fn draw_text(&self, ctx: &mut ClientCtx<'_>, x: f32, y: f32, text: &str) {
        if self.font.0 == 0 {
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
                self.font,
            );
        }
    }

    /// The shell's shaders, registered at init and again after a
    /// renderer restart (the old handles name the old renderer's
    /// table).
    fn register_shell(&mut self, ctx: &mut ClientCtx<'_>) -> Result<(), GameFault> {
        self.font = ctx.assets().register_shader(b"gfx/2d/bigchars", true)?;
        self.white = ctx.assets().register_shader(b"sandbox/ui_solid", true)?;
        self.crosshair = ctx.assets().register_shader(b"gfx/2d/crosshair", true)?;
        self.jump = ctx.assets().register_sound(b"sound/jump.wav");
        self.land = ctx.assets().register_sound(b"sound/land.wav");
        self.teleport = ctx.assets().register_sound(b"sound/teleport.wav");
        Ok(())
    }

    // ANCHOR: draw_hud
    /// The heads-up display: a crosshair at the middle of the
    /// screen and a readout of what the last snapshot said about
    /// the player. It is drawn after the scene, in the same frame,
    /// on a 640x480 virtual canvas that the `ui` crate maps onto
    /// whatever size the display is.
    fn draw_hud(
        &self,
        ctx: &mut ClientCtx<'_>,
        origin: Vec3,
        velocity: Vec3,
        grounded: bool,
        timer_lines: &[String],
    ) {
        let mut canvas = Canvas::new(ctx.draw2d(), [640.0, 480.0], Anchor::Center, self.white);
        canvas.draw_pic(Rect::new(304.0, 224.0, 32.0, 32.0), self.crosshair);

        // The readout hugs the bottom left corner. The top left is
        // where the engine prints console notify lines, and a
        // wide display would leave a centered readout floating in
        // from the edge, so it re-anchors to the left.
        canvas.set_anchor(Anchor::Left);
        let font = GridFont::stock(self.font, [8.0, 8.0]);
        let style = TextStyle {
            scale: 2.0,
            shadow: Some(Shadow {
                offset: [1.0, 1.0],
                rgb: [0.0, 0.0, 0.0],
            }),
            ..TextStyle::default()
        };
        let speed = shared::horizontal_speed(velocity) as i32;
        let lines = [
            format!("SPEED {speed}"),
            format!(
                "POS {} {} {}",
                origin[0] as i32, origin[1] as i32, origin[2] as i32
            ),
            String::from(if grounded { "GROUND" } else { "AIR" }),
        ];
        for (i, line) in lines.iter().enumerate() {
            canvas.draw_text(
                &font,
                [8.0, 418.0 + i as f32 * 18.0],
                line.as_bytes(),
                &style,
            );
        }
        // ANCHOR: draw_timer
        // The course timer hugs the top right corner, clear of the
        // console's notify lines at the top left.
        canvas.set_anchor(Anchor::Right);
        let right = TextStyle {
            align: Align::Right,
            ..style
        };
        for (i, line) in timer_lines.iter().enumerate() {
            canvas.draw_text(
                &font,
                [632.0, 8.0 + i as f32 * 20.0],
                line.as_bytes(),
                &right,
            );
        }
        // ANCHOR_END: draw_timer
    }
    // ANCHOR_END: draw_hud

    // ANCHOR: play_cue
    /// Play the sound for a cue. The player hears their own
    /// movement, so it is a local sound: no position, no entity.
    fn play_cue(&self, ctx: &mut ClientCtx<'_>, cue: Cue) {
        let sound = match cue {
            Cue::Jump => self.jump,
            Cue::Land => self.land,
            Cue::Teleport => self.teleport,
        };
        ctx.sound().start_local_sound(sound, CHAN_LOCAL_SOUND);
        ctx.log().print(
            match cue {
                Cue::Jump => "sandbox client: cue jump\n",
                Cue::Land => "sandbox client: cue land\n",
                Cue::Teleport => "sandbox client: cue teleport\n",
            }
            .as_bytes(),
        );
    }
    // ANCHOR_END: play_cue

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
        self.draw_text(ctx, 232.0, 160.0, "SANDBOX");
        if loading {
            self.draw_text(ctx, 232.0, 240.0, "LOADING");
        } else {
            self.draw_text(ctx, 128.0, 240.0, "ENTER: THE RANGE");
            self.draw_text(ctx, 128.0, 272.0, "C: THE COURSE");
        }
        ctx.draw2d().set_color(None);
    }

    // ANCHOR: start_session
    /// Queue the local session. `sv_pure 0` because pure checks
    /// compare QVM checksums and this game has no QVMs; the map
    /// command spawns the native server and connects the loopback
    /// seat. Guarded so a held key queues once: the phase flips
    /// now, and the shell frame poll would otherwise queue every
    /// frame until the session begins.
    fn start_session(&mut self, ctx: &mut ClientCtx<'_>, map: &str) {
        if self.phase != Phase::Shell {
            return;
        }
        self.phase = Phase::Session;
        ctx.commands()
            .queue(format!("set sv_pure 0; map {map}").as_bytes());
        ctx.log().print(b"sandbox client: entering session\n");
    }
    // ANCHOR_END: start_session
}

impl ClientGame for SandboxClient {
    fn init(&mut self, ctx: &mut ShellCtx<'_>) -> Result<(), GameFault> {
        self.session = None;
        self.register_shell(ctx.client())?;
        ctx.client().commands().queue(BINDINGS.as_bytes());
        self.enter_shell(ctx.client());
        ctx.client().log().print(b"sandbox client: menu\n");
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
        if self.phase == Phase::Shell && frame.loading.is_none() {
            if ctx.client().input().is_down(K_ENTER) {
                self.start_session(ctx.client(), shared::MAP_NAME);
            } else if ctx.client().input().is_down(K_C) {
                self.start_session(ctx.client(), shared::COURSE_MAP_NAME);
            }
        }
        self.draw_shell(ctx.client(), frame.loading.is_some());
        Ok(ShellOutcome { fullscreen: true })
    }

    fn session_begin(
        &mut self,
        ctx: &mut SessionCtx<'_>,
        _info: SessionBeginInfo,
    ) -> Result<(), GameFault> {
        self.phase = Phase::Session;
        let serverinfo = ctx.snapshots().configstring(shared::CS_SERVERINFO).to_vec();
        let mapname =
            info_value(&serverinfo, b"mapname").unwrap_or_else(|| String::from(shared::MAP_NAME));
        let map_path = format!("maps/{mapname}.bsp");
        // ANCHOR: load_world
        ctx.client().assets().load_world(map_path.as_bytes())?;
        // ANCHOR_END: load_world
        self.session = Some(Session {
            map_path: map_path.clone(),
            feet: Feet::default(),
            teleports: Teleports::default(),
            inline_models: Vec::new(),
        });
        ctx.client().input().set_catcher(KeyCatcher(0));
        ctx.client().input().set_cursor_mode(CursorMode::Locked);
        // ANCHOR: mouse_scale
        // The host scales mouse motion by the game's own factor
        // (stock cgame sets it from its zoom) and starts each
        // session at zero, so a game that never says 1.0 gets a
        // mouse that does not turn the view.
        ctx.client().input().set_usercmd_value(0, 1.0);
        // ANCHOR_END: mouse_scale
        ctx.client()
            .log()
            .print(format!("sandbox client: session on {map_path}\n").as_bytes());
        Ok(())
    }

    // ANCHOR: session_frame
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
        let origin = word_vec3(snapshot.player, pw::ORIGIN);
        let angles = word_vec3(snapshot.player, pw::VIEW_ANGLES);
        let velocity = word_vec3(snapshot.player, pw::VELOCITY);
        let grounded = word_i32(snapshot.player, pw::GROUND_ENTITY_NUM) != shared::ENTITYNUM_NONE;
        let view_height = word_i32(snapshot.player, pw::VIEW_HEIGHT);
        let eflags = word_i32(snapshot.player, pw::EFLAGS);
        // ANCHOR: read_timer
        let timer_lines = timer::lines(
            word_i32(snapshot.player, shared::timer::STATE),
            read_time(snapshot.player, shared::timer::START),
            read_time(snapshot.player, shared::timer::ELAPSED),
            read_time(snapshot.player, shared::timer::BEST),
            snapshot.server_time_ms,
        );
        // ANCHOR_END: read_timer
        // ANCHOR: collect_movers
        // Every mover in the snapshot, as the inline model it shows
        // and where its trajectory puts it at the time being drawn.
        // The time is the frame's, not the snapshot's, so a door
        // glides between snapshots instead of stepping with them.
        let movers: Vec<(i32, Vec3)> = snapshot
            .entities
            .iter()
            .filter(|e| word_i32(&e[..], ew::E_TYPE) == shared::ET_MOVER)
            .map(|e| {
                let trajectory = mover_wire::read_pos(&e[..]);
                (
                    word_i32(&e[..], ew::MODEL_INDEX),
                    trajectory.position_at(frame.server_time_ms),
                )
            })
            .collect();
        // ANCHOR_END: collect_movers
        let mut areamask = [0u8; 32];
        let mask_len = snapshot.areamask.len().min(32);
        areamask[..mask_len].copy_from_slice(&snapshot.areamask[..mask_len]);

        let client = ctx.client();
        let display = client.draw2d().display();
        let mut view_origin = origin;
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
            view_axis: shared::angles_to_axis(angles),
            time_ms: frame.server_time_ms,
            flags: 0,
            areamask,
            text: [[0; 32]; 8],
        };
        // The scene is resubmitted every frame: clear, add what
        // we want drawn (the world itself is loaded once at
        // session begin; no entities yet), render. The camera is
        // wherever the last snapshot says the player is, so what
        // we draw is what the server decided, not what the keys
        // just asked for.
        client.scene().clear();
        // ANCHOR: draw_movers
        for (model_index, origin) in movers {
            if let Some(session) = self.session.as_mut()
                && let Some(model) = Self::inline_model(session, client, model_index)
            {
                client.scene().add_entity(&SceneEntity {
                    model,
                    lighting_origin: origin,
                    axis: shared::angles_to_axis([0.0; 3]),
                    origin,
                    old_origin: origin,
                    shader_rgba: [255; 4],
                    ..SceneEntity::default()
                });
            }
        }
        // ANCHOR_END: draw_movers
        client.scene().render(&view)?;
        self.draw_hud(client, origin, velocity, grounded, &timer_lines);
        // ANCHOR: cue_detect
        let cues = self.session.as_mut().map(|session| {
            [
                session.feet.step(grounded, velocity[2]),
                session.teleports.step(eflags),
            ]
        });
        for cue in cues.into_iter().flatten().flatten() {
            self.play_cue(client, cue);
        }
        // ANCHOR_END: cue_detect
        Ok(())
    }
    // ANCHOR_END: session_frame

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
                "sandbox client: menu (session ended, entries {})\n",
                self.shell_entries
            )
            .as_bytes(),
        );
        Ok(())
    }

    fn key_event(&mut self, ctx: &mut ClientCtx<'_>, event: KeyEvent) -> Result<(), GameFault> {
        match (self.phase, event.key, event.down) {
            (Phase::Shell, K_ENTER | K_MOUSE1, true) => self.start_session(ctx, shared::MAP_NAME),
            (Phase::Shell, K_C, true) => self.start_session(ctx, shared::COURSE_MAP_NAME),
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
                // Escape in session: there is no in-game menu
                // yet, so leaving to the menu is the answer.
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
            // The old handles name the old renderer's models.
            session.inline_models.clear();
            ctx.client()
                .assets()
                .load_world(session.map_path.as_bytes())?;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructor_builds_a_fresh_game() {
        let _game = new();
    }

    #[test]
    fn info_value_reads_mapname() {
        let info = b"\\mapname\\range\\sv_maxclients\\8";
        assert_eq!(info_value(info, b"mapname").as_deref(), Some("range"));
        assert_eq!(info_value(info, b"missing"), None);
    }
}
