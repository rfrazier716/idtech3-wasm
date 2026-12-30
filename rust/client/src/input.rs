//! M6.3 input and usercmd path: key/button state, bindings needed by
//! input, mouse/joystick intake, view angles, command creation,
//! packet pacing/duplication inputs, and prediction timing inputs.
//! C reference: cl_input.c, cl_keys.c binding parse, cl_cgame.c time
//! delta. Console editing/UI/cgame key delivery remain 8.1/M6.4; this
//! module returns bound non-button commands as ordered
//! `Effect::Command`s for the host command buffer instead of
//! executing them.

use super::{ClientCore, Effect, Effects, SessionState, Step, UserCmd};
use alloc::{format, string::String, vec::Vec};

/// Engine key count from `engine/code/client/keycodes.h`: the
/// gamepad block runs `K_PAD0_A` 340 through the triggers
/// `K_PAD0_LEFTTRIGGER` 363 and `K_PAD0_RIGHTTRIGGER` 364, then
/// misc/paddle/touchpad keys to `K_CONSOLE` 371, and `MAX_KEYS`
/// is the next enumerator, 372. Keys are `0..MAX_KEYS`.
pub const MAX_KEYS: usize = 372;
const K_ESCAPE: i32 = 27;
const CMD_BACKUP: usize = 64;
const PACKET_BACKUP: usize = 32;
const MAX_PACKET_USERCMDS: i32 = 32;
const BUTTON_TALK: u32 = 2;
const BUTTON_WALKING: u32 = 16;
const BUTTON_ANY: u32 = 2048;
pub const KEYCATCH_CONSOLE: i32 = 1;
pub const KEYCATCH_UI: i32 = 2;
pub const KEYCATCH_MESSAGE: i32 = 4;
pub const KEYCATCH_CGAME: i32 = 8;

/// `kbutton_t` (client.h:488): two key sources may hold one button;
/// partial-frame msec gives exact subframe movement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyButton {
    pub down: [i32; 2],
    pub downtime: u32,
    pub msec: u32,
    pub active: bool,
    pub was_pressed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputAction {
    Left,
    Right,
    Forward,
    Back,
    Lookup,
    Lookdown,
    MoveLeft,
    MoveRight,
    Strafe,
    Speed,
    Up,
    Down,
    Button(u8),
    MLook,
    VoipRecord,
    CenterView,
}

impl InputAction {
    fn from_command(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"left" => Self::Left,
            b"right" => Self::Right,
            b"forward" => Self::Forward,
            b"back" => Self::Back,
            b"lookup" => Self::Lookup,
            b"lookdown" => Self::Lookdown,
            b"moveleft" => Self::MoveLeft,
            b"moveright" => Self::MoveRight,
            b"strafe" => Self::Strafe,
            b"speed" => Self::Speed,
            b"moveup" => Self::Up,
            b"movedown" => Self::Down,
            b"attack" | b"button0" => Self::Button(0),
            b"button1" => Self::Button(1),
            b"button2" => Self::Button(2),
            b"button3" => Self::Button(3),
            b"button4" => Self::Button(4),
            b"button5" => Self::Button(5),
            b"button6" => Self::Button(6),
            b"button7" => Self::Button(7),
            b"button8" => Self::Button(8),
            b"button9" => Self::Button(9),
            b"button10" => Self::Button(10),
            b"button11" => Self::Button(11),
            b"button12" => Self::Button(12),
            b"button13" => Self::Button(13),
            b"button14" => Self::Button(14),
            b"button15" => Self::Button(15),
            b"mlook" => Self::MLook,
            b"voiprecord" => Self::VoipRecord,
            _ => return None,
        })
    }
}

/// Gameplay input surface. `buttons`/`mouse_dx`/`mouse_dy` keep the
/// M5 scaffold fields as the latest generated button bits and the
/// current mouse accumulator view.
#[derive(Clone, Debug, PartialEq)]
pub struct InputState {
    pub buttons: u32,
    pub view_angles: [f32; 3],
    pub mouse_dx: i32,
    pub mouse_dy: i32,
    pub actions: [KeyButton; 12],
    pub command_buttons: [KeyButton; 16],
    pub voip_record: KeyButton,
    pub mlooking: bool,
    pub bindings: Vec<Vec<u8>>,
    /// Set by a change to `bindings`, for whoever saves them.
    pub bindings_modified: bool,
    pub keys_down: Vec<bool>,
    pub key_repeats: Vec<i32>,
    pub any_key_down: i32,
    pub catcher: i32,
    pub mouse_accum_dx: [i32; 2],
    pub mouse_accum_dy: [i32; 2],
    pub mouse_index: usize,
    pub joystick_axis: [i32; 16],
    pub frame_time_ms: i32,
    pub frame_msec: u32,
    pub old_frame_time_ms: i32,
    pub cgame_weapon: i32,
    pub cgame_sensitivity: f32,
    pub paused: bool,
    /// Cbot intent queued for the next generated usercmd (M7.3
    /// interlace). Profiling instrument only; distribution builds
    /// never queue one. Consumed by `make_usercmd` in place of
    /// keyboard/mouse/joystick sampling, entering the same
    /// ring/packet path as a generated cmd.
    pub pending_injected: Option<InjectedCmd>,
}

/// One cbot intent in usercmd space (angles already converted
/// from absolute by the shim's delta-angle leg).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct InjectedCmd {
    pub view_angles: [f32; 3],
    pub buttons: u32,
    pub weapon: u8,
    pub forward: i8,
    pub right: i8,
    pub up: i8,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            buttons: 0,
            view_angles: [0.0; 3],
            mouse_dx: 0,
            mouse_dy: 0,
            actions: [KeyButton::default(); 12],
            command_buttons: [KeyButton::default(); 16],
            voip_record: KeyButton::default(),
            mlooking: false,
            bindings_modified: false,
            bindings: alloc::vec![Vec::new(); MAX_KEYS],
            keys_down: alloc::vec![false; MAX_KEYS],
            key_repeats: alloc::vec![0; MAX_KEYS],
            any_key_down: 0,
            catcher: 0,
            mouse_accum_dx: [0; 2],
            mouse_accum_dy: [0; 2],
            mouse_index: 0,
            joystick_axis: [0; 16],
            frame_time_ms: 0,
            frame_msec: 1,
            old_frame_time_ms: 0,
            cgame_weapon: 0,
            cgame_sensitivity: 1.0,
            paused: false,
            pending_injected: None,
        }
    }
}

/// `outPacket_t`: cmd number/server time/realtime per sent packet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutPacket {
    pub cmd_number: i32,
    pub server_time_ms: i32,
    pub realtime_ms: i32,
}

/// Prediction timing inputs (cl_cgame.c CL_AdjustTimeDelta /
/// CL_SetCGameTime legs). Cgame prediction itself is M6.4.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PredictionTiming {
    pub server_time_delta: i32,
    pub old_server_time_ms: i32,
    pub old_frame_server_time_ms: i32,
    pub extrapolated_snapshot: bool,
}

fn clamp_char(v: i32) -> i8 {
    v.clamp(-127, 127) as i8
}
fn angle_to_short(x: f32) -> i32 {
    ((x * 65536.0 / 360.0) as i32) & 65535
}

impl ClientCore {
    fn action_button(&mut self, action: InputAction) -> Option<&mut KeyButton> {
        let index = match action {
            InputAction::Left => 0,
            InputAction::Right => 1,
            InputAction::Forward => 2,
            InputAction::Back => 3,
            InputAction::Lookup => 4,
            InputAction::Lookdown => 5,
            InputAction::MoveLeft => 6,
            InputAction::MoveRight => 7,
            InputAction::Strafe => 8,
            InputAction::Speed => 9,
            InputAction::Up => 10,
            InputAction::Down => 11,
            InputAction::Button(n) => return self.input.command_buttons.get_mut(n as usize),
            InputAction::VoipRecord => return Some(&mut self.input.voip_record),
            InputAction::MLook | InputAction::CenterView => return None,
        };
        Some(&mut self.input.actions[index])
    }
    fn action_active(&self, action: InputAction) -> bool {
        let index = match action {
            InputAction::Left => 0,
            InputAction::Right => 1,
            InputAction::Forward => 2,
            InputAction::Back => 3,
            InputAction::Lookup => 4,
            InputAction::Lookdown => 5,
            InputAction::MoveLeft => 6,
            InputAction::MoveRight => 7,
            InputAction::Strafe => 8,
            InputAction::Speed => 9,
            InputAction::Up => 10,
            InputAction::Down => 11,
            _ => return false,
        };
        self.input.actions[index].active
    }

    /// +forward/-attack style console commands (IN_Init,
    /// cl_input.c:935-998): name includes the +/- prefix; key
    /// number rides Cmd_Argv(1) in C, absent means typed.
    pub fn input_command(&mut self, name: &[u8], key: Option<i32>, time_ms: u32) -> Effects {
        let (down, bare) = match name.first() {
            Some(b'+') => (true, &name[1..]),
            Some(b'-') => (false, &name[1..]),
            _ if name == b"centerview" => {
                self.center_view();
                return Self::done(Vec::new());
            }
            _ => return Self::done(Vec::new()),
        };
        match InputAction::from_command(bare) {
            Some(action) if down => self.input_action_down(action, key, time_ms),
            Some(action) => self.input_action_up(action, key, time_ms),
            None => Self::done(Vec::new()),
        }
    }

    /// IN_KeyDown (cl_input.c:73). `key: None` is typed at console.
    pub fn input_action_down(
        &mut self,
        action: InputAction,
        key: Option<i32>,
        time_ms: u32,
    ) -> Effects {
        let mut effects = Vec::new();
        match action {
            InputAction::MLook => {
                self.input.mlooking = true;
                return Self::done(effects);
            }
            InputAction::CenterView => {
                self.center_view();
                return Self::done(effects);
            }
            _ => {}
        }
        let k = key.unwrap_or(-1);
        let Some(b) = self.action_button(action) else {
            return Self::done(effects);
        };
        if k == b.down[0] || k == b.down[1] {
            return Self::done(effects);
        }
        if b.down[0] == 0 {
            b.down[0] = k;
        } else if b.down[1] == 0 {
            b.down[1] = k;
        } else {
            Self::console(
                &mut effects,
                b"Three keys down for a button!\n".to_vec(),
                false,
            );
            return Self::done(effects);
        }
        if b.active {
            return Self::done(effects);
        }
        b.downtime = time_ms;
        b.active = true;
        b.was_pressed = true;
        Self::done(effects)
    }

    /// IN_KeyUp (cl_input.c:103).
    pub fn input_action_up(
        &mut self,
        action: InputAction,
        key: Option<i32>,
        time_ms: u32,
    ) -> Effects {
        let effects = Vec::new();
        match action {
            InputAction::MLook => {
                self.input.mlooking = false;
                if !self.settings.freelook {
                    self.center_view();
                }
                return Self::done(effects);
            }
            InputAction::CenterView => return Self::done(effects),
            _ => {}
        }
        let frame_msec = self.input.frame_msec;
        let Some(b) = self.action_button(action) else {
            return Self::done(effects);
        };
        let Some(k) = key else {
            b.down = [0, 0];
            b.active = false;
            return Self::done(effects);
        };
        if b.down[0] == k {
            b.down[0] = 0;
        } else if b.down[1] == k {
            b.down[1] = 0;
        } else {
            return Self::done(effects);
        }
        if b.down[0] != 0 || b.down[1] != 0 {
            return Self::done(effects);
        }
        b.active = false;
        if time_ms != 0 {
            b.msec = b.msec.wrapping_add(time_ms.wrapping_sub(b.downtime));
        } else {
            b.msec += frame_msec / 2;
        }
        Self::done(effects)
    }

    /// IN_CenterView: pitch from snapshot delta angle word 0.
    pub fn center_view(&mut self) {
        let delta = self.snap.player[16].as_i32();
        self.input.view_angles[0] = -((delta as f32) * (360.0 / 65536.0));
    }

    pub fn set_binding(&mut self, key: i32, binding: &[u8]) {
        if (0..MAX_KEYS as i32).contains(&key) {
            self.input.bindings[key as usize] = binding.to_vec();
            self.input.bindings_modified = true;
        }
    }
    pub fn binding(&self, key: i32) -> &[u8] {
        if (0..MAX_KEYS as i32).contains(&key) {
            &self.input.bindings[key as usize]
        } else {
            b""
        }
    }
    pub fn key_for_binding(&self, binding: &[u8]) -> i32 {
        self.input
            .bindings
            .iter()
            .position(|b| b.eq_ignore_ascii_case(binding))
            .map(|i| i as i32)
            .unwrap_or(-1)
    }
    pub fn unbind_all(&mut self) {
        self.input.bindings_modified = true;
        for b in &mut self.input.bindings {
            b.clear();
        }
    }
    /// Single-owner key state (E4.4): retained C `keys[]` is a
    /// mirror named for deletion; these accessors are the truth
    /// bind commands, UI traps, and gameplay all read.
    pub fn key_is_down(&self, key: i32) -> bool {
        (0..MAX_KEYS as i32).contains(&key) && self.input.keys_down[key as usize]
    }
    pub fn binding_entries(&self) -> Vec<(i32, Vec<u8>)> {
        self.input
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.is_empty())
            .map(|(k, b)| (k as i32, b.clone()))
            .collect()
    }

    /// CL_ParseBinding (cl_keys.c:1192): `+` commands drive input
    /// actions with key/time discrimination; other commands return as
    /// `Effect::Command` on press when catcher rules allow.
    pub fn parse_binding(&mut self, key: i32, down: bool, time_ms: u32) -> Effects {
        let mut effects = Vec::new();
        if self.state == SessionState::Disconnected && self.input.catcher == 0 {
            return Self::done(effects);
        }
        let binding = self.binding(key).to_vec();
        if binding.is_empty() {
            return Self::done(effects);
        }
        let all = self.input.catcher == 0;
        let allow_up = self.state != SessionState::Disconnected;
        for part in binding.split(|&b| b == b';') {
            let part = trim(part);
            if part.is_empty() {
                continue;
            }
            if part[0] == b'+' {
                if all || (allow_up && !down) {
                    let name = trim(&part[1..]);
                    let name = name
                        .split(|b| b.is_ascii_whitespace())
                        .next()
                        .unwrap_or(name);
                    if let Some(action) = InputAction::from_command(&lower(name)) {
                        let e = if down {
                            self.input_action_down(action, Some(key), time_ms)
                        } else {
                            self.input_action_up(action, Some(key), time_ms)
                        };
                        effects.extend(e.effects);
                    } else {
                        // Unknown +command stays a host console command
                        // with C's key/time parameters appended.
                        let sign = if down { '+' } else { '-' };
                        let line = format!(
                            "{}{} {} {}\n",
                            sign,
                            String::from_utf8_lossy(name),
                            key,
                            time_ms
                        )
                        .into_bytes();
                        effects.push(Effect::Command { line });
                    }
                }
            } else if down && (all || self.bind_ui_command(part)) {
                let mut line = part.to_vec();
                line.push(b'\n');
                effects.push(Effect::Command { line });
            }
        }
        Self::done(effects)
    }
    fn bind_ui_command(&self, cmd: &[u8]) -> bool {
        if self.input.catcher & KEYCATCH_CONSOLE != 0 {
            return false;
        }
        cmd.eq_ignore_ascii_case(b"toggleconsole") || cmd.eq_ignore_ascii_case(b"togglemenu")
    }

    /// Gameplay leg of CL_KeyDownEvent/CL_KeyUpEvent: key state,
    /// anykeydown, binding parse. Escape/console/UI/cgame delivery
    /// are retained-service/host legs (8.1/M6.4), not dropped here:
    /// catcher state is recorded and BUTTON_TALK derives from it.
    pub fn key_event(&mut self, key: i32, down: bool, time_ms: u32) -> Effects {
        let mut effects = Vec::new();
        if !(0..MAX_KEYS as i32).contains(&key) {
            return Self::done(effects);
        }
        let k = key as usize;
        if down {
            self.input.keys_down[k] = true;
            self.input.key_repeats[k] += 1;
            if self.input.key_repeats[k] == 1 {
                self.input.any_key_down += 1;
            }
        } else {
            self.input.key_repeats[k] = 0;
            self.input.keys_down[k] = false;
            self.input.any_key_down = (self.input.any_key_down - 1).max(0);
        }
        // Escape down never runs its binding: CL_KeyDownEvent
        // handles the key itself and returns before the parse.
        if !(down && key == K_ESCAPE) {
            effects.extend(self.parse_binding(key, down, time_ms).effects);
        }
        Self::done(effects)
    }

    pub fn clear_key_states(&mut self, time_ms: u32) -> Effects {
        let mut effects = Vec::new();
        for key in 0..MAX_KEYS as i32 {
            if self.input.keys_down[key as usize] {
                effects.extend(self.key_event(key, false, time_ms).effects);
            }
            self.input.keys_down[key as usize] = false;
            self.input.key_repeats[key as usize] = 0;
        }
        self.input.any_key_down = 0;
        Self::done(effects)
    }
    pub fn set_key_catcher(&mut self, catcher: i32, time_ms: u32) -> Effects {
        let mut effects = Vec::new();
        if catcher != self.input.catcher {
            effects.extend(self.clear_key_states(time_ms).effects);
        }
        self.input.catcher = catcher;
        Self::done(effects)
    }

    /// CL_MouseEvent: UI/cgame catchers consume in host (M6.4/8.1);
    /// gameplay accumulates. Returns true when accumulated.
    pub fn mouse_event(&mut self, dx: i32, dy: i32) -> bool {
        if self.input.catcher & (KEYCATCH_UI | KEYCATCH_CGAME) != 0 {
            return false;
        }
        let i = self.input.mouse_index;
        self.input.mouse_accum_dx[i] += dx;
        self.input.mouse_accum_dy[i] += dy;
        self.input.mouse_dx = self.input.mouse_accum_dx[i];
        self.input.mouse_dy = self.input.mouse_accum_dy[i];
        true
    }

    /// CL_JoystickEvent: values stay set until changed.
    pub fn joystick_event(&mut self, axis: i32, value: i32) -> Effects {
        let mut effects = Vec::new();
        if !(0..16).contains(&axis) {
            effects.push(Effect::Error {
                code: 1,
                reason: format!("CL_JoystickEvent: bad axis {axis}").into_bytes(),
            });
            return Self::done(effects);
        }
        self.input.joystick_axis[axis as usize] = value;
        Self::done(effects)
    }

    fn key_state(&mut self, action: InputAction) -> f32 {
        let frame_time = self.input.frame_time_ms;
        let frame_msec = self.input.frame_msec.max(1);
        let Some(b) = self.action_button(action) else {
            return 0.0;
        };
        let mut msec = b.msec as i32;
        b.msec = 0;
        if b.active {
            if b.downtime == 0 {
                msec = frame_time;
            } else {
                msec += frame_time.wrapping_sub(b.downtime as i32);
            }
            b.downtime = frame_time as u32;
        }
        (msec as f32 / frame_msec as f32).clamp(0.0, 1.0)
    }

    fn adjust_angles(&mut self) {
        let speed = if self.action_active(InputAction::Speed) {
            0.001 * self.input.frame_msec as f32 * self.settings.angle_speed_key
        } else {
            0.001 * self.input.frame_msec as f32
        };
        if !self.action_active(InputAction::Strafe) {
            let right = self.key_state(InputAction::Right);
            let left = self.key_state(InputAction::Left);
            self.input.view_angles[1] -= speed * self.settings.yaw_speed * right;
            self.input.view_angles[1] += speed * self.settings.yaw_speed * left;
        }
        let lookup = self.key_state(InputAction::Lookup);
        let lookdown = self.key_state(InputAction::Lookdown);
        self.input.view_angles[0] -= speed * self.settings.pitch_speed * lookup;
        self.input.view_angles[0] += speed * self.settings.pitch_speed * lookdown;
    }

    /// CL_CreateCmd + CL_CreateNewCommands frame timing. `now_ms` is
    /// com_frameTime; server time comes from prediction timing state
    /// (or snapshot time before first adjustment).
    pub fn make_usercmd(&mut self, now_ms: i32) -> Result<UserCmd, Step> {
        self.input.frame_time_ms = now_ms;
        let frame_msec = now_ms
            .wrapping_sub(self.input.old_frame_time_ms)
            .clamp(1, 200);
        self.input.frame_msec = frame_msec as u32;
        self.input.old_frame_time_ms = now_ms;
        let cmd = match self.input.pending_injected.take() {
            Some(injected) => {
                self.input.view_angles = injected.view_angles;
                self.input.buttons = injected.buttons;
                UserCmd {
                    server_time_ms: self.server_time_ms,
                    angles: injected.view_angles.map(angle_to_short),
                    buttons: injected.buttons,
                    weapon: injected.weapon,
                    forward: injected.forward,
                    right: injected.right,
                    up: injected.up,
                }
            }
            None => self.create_cmd(),
        };
        self.cmd_number += 1;
        if self.cmds.len() < CMD_BACKUP {
            self.cmds.resize(CMD_BACKUP, UserCmd::default());
        }
        self.cmds[(self.cmd_number as usize) & (CMD_BACKUP - 1)] = cmd;
        Ok(cmd)
    }

    fn create_cmd(&mut self) -> UserCmd {
        let old_angles = self.input.view_angles;
        self.adjust_angles();
        let mut cmd = UserCmd::default();
        // CL_CmdButtons: bits 0..14 (button15 has no bit in C loop).
        for (i, b) in self.input.command_buttons.iter_mut().enumerate().take(15) {
            if b.active || b.was_pressed {
                cmd.buttons |= 1 << i;
            }
            b.was_pressed = false;
        }
        if self.input.catcher != 0 {
            cmd.buttons |= BUTTON_TALK;
        }
        if self.input.any_key_down > 0 && self.input.catcher == 0 {
            cmd.buttons |= BUTTON_ANY;
        }
        // CL_KeyMove
        let running = self.action_active(InputAction::Speed) ^ self.settings.run;
        let movespeed = if running {
            cmd.buttons &= !BUTTON_WALKING;
            127
        } else {
            cmd.buttons |= BUTTON_WALKING;
            64
        };
        let mut forward = 0i32;
        let mut side = 0i32;
        let mut up = 0i32;
        if self.action_active(InputAction::Strafe) {
            side += (movespeed as f32 * self.key_state(InputAction::Right)) as i32;
            side -= (movespeed as f32 * self.key_state(InputAction::Left)) as i32;
        }
        side += (movespeed as f32 * self.key_state(InputAction::MoveRight)) as i32;
        side -= (movespeed as f32 * self.key_state(InputAction::MoveLeft)) as i32;
        up += (movespeed as f32 * self.key_state(InputAction::Up)) as i32;
        up -= (movespeed as f32 * self.key_state(InputAction::Down)) as i32;
        forward += (movespeed as f32 * self.key_state(InputAction::Forward)) as i32;
        forward -= (movespeed as f32 * self.key_state(InputAction::Back)) as i32;
        cmd.forward = clamp_char(forward);
        cmd.right = clamp_char(side);
        cmd.up = clamp_char(up);
        self.mouse_move(&mut cmd);
        self.joystick_move(&mut cmd);
        if self.input.view_angles[0] - old_angles[0] > 90.0 {
            self.input.view_angles[0] = old_angles[0] + 90.0;
        } else if old_angles[0] - self.input.view_angles[0] > 90.0 {
            self.input.view_angles[0] = old_angles[0] - 90.0;
        }
        cmd.weapon = self.input.cgame_weapon as u8;
        // cl_input.c:565 cmd->serverTime = cl.serverTime, zero
        // before first snapshot; no snapshot-time fallback.
        cmd.server_time_ms = self.server_time_ms;
        for (angle, view) in cmd.angles.iter_mut().zip(self.input.view_angles) {
            *angle = angle_to_short(view);
        }
        self.input.buttons = cmd.buttons;
        cmd
    }

    fn mouse_move(&mut self, cmd: &mut UserCmd) {
        let (mut mx, mut my) = if self.settings.mouse_filter {
            (
                (self.input.mouse_accum_dx[0] + self.input.mouse_accum_dx[1]) as f32 * 0.5,
                (self.input.mouse_accum_dy[0] + self.input.mouse_accum_dy[1]) as f32 * 0.5,
            )
        } else {
            let i = self.input.mouse_index;
            (
                self.input.mouse_accum_dx[i] as f32,
                self.input.mouse_accum_dy[i] as f32,
            )
        };
        self.input.mouse_index ^= 1;
        let i = self.input.mouse_index;
        self.input.mouse_accum_dx[i] = 0;
        self.input.mouse_accum_dy[i] = 0;
        self.input.mouse_dx = 0;
        self.input.mouse_dy = 0;
        if mx == 0.0 && my == 0.0 {
            return;
        }
        let frame_msec = self.input.frame_msec.max(1) as f32;
        if self.settings.mouse_accel != 0.0 {
            if self.settings.mouse_accel_style == 0 {
                let rate = sqrt_f32(mx * mx + my * my) / frame_msec;
                let accel = self.settings.sensitivity + rate * self.settings.mouse_accel;
                mx *= accel;
                my *= accel;
            } else {
                let offset = self.settings.mouse_accel_offset;
                let px = powf_f32(mx.abs() / frame_msec / offset, self.settings.mouse_accel);
                let py = powf_f32(my.abs() / frame_msec / offset, self.settings.mouse_accel);
                mx = self.settings.sensitivity * (mx + if mx < 0.0 { -px } else { px } * offset);
                my = self.settings.sensitivity * (my + if my < 0.0 { -py } else { py } * offset);
            }
        } else {
            mx *= self.settings.sensitivity;
            my *= self.settings.sensitivity;
        }
        mx *= self.input.cgame_sensitivity;
        my *= self.input.cgame_sensitivity;
        if self.action_active(InputAction::Strafe) {
            cmd.right = clamp_char(cmd.right as i32 + (self.settings.mouse_side * mx) as i32);
        } else {
            self.input.view_angles[1] -= self.settings.mouse_yaw * mx;
        }
        if (self.input.mlooking || self.settings.freelook)
            && !self.action_active(InputAction::Strafe)
        {
            self.input.view_angles[0] += self.settings.mouse_pitch * my;
        } else {
            cmd.forward =
                clamp_char(cmd.forward as i32 - (self.settings.mouse_forward * my) as i32);
        }
    }

    fn joystick_move(&mut self, cmd: &mut UserCmd) {
        let axis = |n: i32| self.input.joystick_axis[n.clamp(0, 15) as usize] as f32;
        let yaw = self.settings.joy_yaw * axis(self.settings.joy_yaw_axis);
        let right = self.settings.joy_side * axis(self.settings.joy_side_axis);
        let forward = self.settings.joy_forward * axis(self.settings.joy_forward_axis);
        let pitch = self.settings.joy_pitch * axis(self.settings.joy_pitch_axis);
        let up = self.settings.joy_up * axis(self.settings.joy_up_axis);
        if !(self.action_active(InputAction::Speed) ^ self.settings.run) {
            cmd.buttons |= BUTTON_WALKING;
        }
        let anglespeed = if self.action_active(InputAction::Speed) {
            0.001 * self.input.frame_msec as f32 * self.settings.angle_speed_key
        } else {
            0.001 * self.input.frame_msec as f32
        };
        if !self.action_active(InputAction::Strafe) {
            self.input.view_angles[1] += anglespeed * yaw;
            cmd.right = clamp_char(cmd.right as i32 + right as i32);
        } else {
            self.input.view_angles[1] += anglespeed * right;
            cmd.right = clamp_char(cmd.right as i32 + yaw as i32);
        }
        if self.input.mlooking {
            self.input.view_angles[0] += anglespeed * forward;
            cmd.forward = clamp_char(cmd.forward as i32 + pitch as i32);
        } else {
            self.input.view_angles[0] += anglespeed * pitch;
            cmd.forward = clamp_char(cmd.forward as i32 + forward as i32);
        }
        cmd.up = clamp_char(cmd.up as i32 + up as i32);
    }

    /// Cbot injection point, preserved exactly: injected cmd enters
    /// the same ring/packet path as generated cmds, never a second
    /// transport. Removable by deleting this method and its host
    /// wrapper; no other state depends on injection.
    /// Queue one cbot intent for the next `make_usercmd`, which
    /// stamps server time and angles exactly as generated cmds
    /// are stamped. `None` clears a queued intent (instrument
    /// turned off mid-frame).
    pub fn queue_injected_usercmd(&mut self, injected: Option<InjectedCmd>) {
        self.input.pending_injected = injected;
    }

    pub fn inject_usercmd(&mut self, cmd: UserCmd) -> Step {
        self.cmd_number += 1;
        if self.cmds.len() < CMD_BACKUP {
            self.cmds.resize(CMD_BACKUP, UserCmd::default());
        }
        self.cmds[(self.cmd_number as usize) & (CMD_BACKUP - 1)] = cmd;
        self.input.buttons = cmd.buttons;
        Step::Done
    }

    pub fn cmd_at(&self, cmd_number: i32) -> UserCmd {
        if self.cmds.len() < CMD_BACKUP {
            return UserCmd::default();
        }
        self.cmds[(cmd_number as usize) & (CMD_BACKUP - 1)]
    }

    /// CL_ReadyToSendPacket (cl_input.c:665). Rate pacing for
    /// snapshots is server-side from userinfo `rate`; client packet
    /// pacing is maxpackets plus download/connect gates here.
    pub fn ready_to_send_packet(&mut self, now_ms: i32) -> bool {
        // CA_CINEMATIC gate (cl_input.c:677,754): demo or cinematic
        // sends nothing, in ready check and packet write alike.
        if self.demo_playing || self.state == SessionState::Demo || self.cgame.cinematic {
            return false;
        }
        if !self.download_temp_name.is_empty() && now_ms.wrapping_sub(self.last_packet_sent_ms) < 50
        {
            return false;
        }
        if self.state != SessionState::Active
            && self.state != SessionState::Primed
            && self.download_temp_name.is_empty()
            && now_ms.wrapping_sub(self.last_packet_sent_ms) < 1000
        {
            return false;
        }
        if self
            .server_facts
            .as_ref()
            .is_some_and(|f| f.locality == netcode::transport::Locality::Local)
        {
            return true;
        }
        if self.settings.lan_force_packets
            && self
                .server_facts
                .as_ref()
                .is_some_and(|f| f.locality == netcode::transport::Locality::Lan)
        {
            return true;
        }
        self.settings.max_packets = self.settings.max_packets.clamp(15, 125);
        if self.out_packet_info.len() < PACKET_BACKUP {
            self.out_packet_info
                .resize(PACKET_BACKUP, OutPacket::default());
        }
        let old = ((self.outgoing.sequence - 1) & 31) as usize;
        let delta = now_ms.wrapping_sub(self.out_packet_info[old].realtime_ms);
        delta >= 1000 / self.settings.max_packets
    }

    /// CL_SendCmd: create (primed+) then ready-gate then write.
    pub fn send_cmd(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        if matches!(
            self.state,
            SessionState::Disconnected | SessionState::Connecting | SessionState::Challenging
        ) {
            return Self::done(effects);
        }
        if self.input.paused {
            return Self::done(effects);
        }
        // CL_SendCmd reads cls.realtime; a standalone caller reading
        // is observed monotonically, never assigned (see
        // advance_frame_time/observe_time).
        let now_ms = self.observe_time(now_ms);
        if matches!(self.state, SessionState::Primed | SessionState::Active) {
            let _ = self.make_usercmd(now_ms);
        }
        if !self.ready_to_send_packet(now_ms) {
            if self.settings.show_send {
                Self::console(&mut effects, b". ".to_vec(), false);
            }
            return Self::done(effects);
        }
        effects.extend(self.write_packet().effects);
        Self::done(effects)
    }

    /// Prediction timing: first snapshot / adjust / set cgame time
    /// legs. Returns server time for usercmd generation.
    pub fn first_snapshot_timing(&mut self, now_ms: i32) {
        self.prediction.server_time_delta = self.snap.summary.server_time_ms - now_ms;
        self.prediction.old_server_time_ms = self.snap.summary.server_time_ms;
    }
    pub fn adjust_time_delta(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        self.new_snapshots = false;
        if self.demo_playing {
            return Self::done(effects);
        }
        let new_delta = self.snap.summary.server_time_ms - now_ms;
        let delta_delta = (new_delta - self.prediction.server_time_delta).abs();
        if delta_delta > 500 {
            self.prediction.server_time_delta = new_delta;
            self.prediction.old_server_time_ms = self.snap.summary.server_time_ms;
            self.server_time_ms = self.snap.summary.server_time_ms;
            if self.settings.show_time_delta {
                Self::console(&mut effects, b"<RESET> ".to_vec(), false);
            }
        } else if delta_delta > 100 {
            if self.settings.show_time_delta {
                Self::console(&mut effects, b"<FAST> ".to_vec(), false);
            }
            self.prediction.server_time_delta =
                (self.prediction.server_time_delta + new_delta) >> 1;
        } else if self.settings.timescale == 0.0 || self.settings.timescale == 1.0 {
            if self.prediction.extrapolated_snapshot {
                self.prediction.extrapolated_snapshot = false;
                self.prediction.server_time_delta -= 2;
            } else {
                self.prediction.server_time_delta += 1;
            }
        }
        if self.settings.show_time_delta {
            Self::console(
                &mut effects,
                format!("{} ", self.prediction.server_time_delta).into_bytes(),
                false,
            );
        }
        Self::done(effects)
    }
    pub fn prediction_server_time(&mut self, now_ms: i32) -> Effects {
        let mut effects = Vec::new();
        if self.snap.summary.server_time_ms < self.prediction.old_frame_server_time_ms {
            effects.push(Effect::Error {
                code: 1,
                reason: b"cl.snap.serverTime < cl.oldFrameServerTime".to_vec(),
            });
            return Self::done(effects);
        }
        self.prediction.old_frame_server_time_ms = self.snap.summary.server_time_ms;
        if !(self.demo_playing && self.settings.freeze_demo) {
            let tn = self.settings.time_nudge.clamp(-30, 30);
            self.server_time_ms = now_ms + self.prediction.server_time_delta - tn;
            if self.server_time_ms < self.prediction.old_server_time_ms {
                self.server_time_ms = self.prediction.old_server_time_ms;
            }
            self.prediction.old_server_time_ms = self.server_time_ms;
            if now_ms + self.prediction.server_time_delta >= self.snap.summary.server_time_ms - 5 {
                self.prediction.extrapolated_snapshot = true;
            }
        }
        if self.new_snapshots {
            effects.extend(self.adjust_time_delta(now_ms).effects);
        }
        Self::done(effects)
    }

    pub(crate) fn packet_usercmd_count(&mut self) -> (i32, bool) {
        self.settings.packet_dup = self.settings.packet_dup.clamp(0, 5);
        if self.out_packet_info.len() < PACKET_BACKUP {
            self.out_packet_info
                .resize(PACKET_BACKUP, OutPacket::default());
        }
        let old = ((self.outgoing.sequence - 1 - self.settings.packet_dup) & 31) as usize;
        let mut count = self.cmd_number - self.out_packet_info[old].cmd_number;
        let overflow = count > MAX_PACKET_USERCMDS;
        if overflow {
            count = MAX_PACKET_USERCMDS;
        }
        (count, overflow)
    }
    pub(crate) fn record_out_packet(&mut self, last_cmd: UserCmd) {
        if self.out_packet_info.len() < PACKET_BACKUP {
            self.out_packet_info
                .resize(PACKET_BACKUP, OutPacket::default());
        }
        if self.out_packets.len() < PACKET_BACKUP {
            self.out_packets.resize(PACKET_BACKUP, (0, 0));
        }
        let slot = (self.outgoing.sequence & 31) as usize;
        self.out_packet_info[slot] = OutPacket {
            cmd_number: self.cmd_number,
            server_time_ms: last_cmd.server_time_ms,
            realtime_ms: self.realtime_ms,
        };
        self.out_packets[slot] = (last_cmd.server_time_ms, self.realtime_ms);
        self.last_packet_sent_ms = self.realtime_ms;
    }
}

/// Pure-Rust float math for mouse accel (client is no_std; no libm
/// dependency for two call sites). Deterministic across hosts.
fn sqrt_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..5 {
        y = 0.5 * (y + x / y);
    }
    y
}
fn ln_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let bits = x.to_bits();
    let exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mantissa = f32::from_bits((bits & 0x7f_ffff) | 0x3f80_0000);
    // ln(m) via atanh series, m in [1,2).
    let t = (mantissa - 1.0) / (mantissa + 1.0);
    let t2 = t * t;
    let mut sum = 0.0f32;
    let mut term = t;
    for n in 0..12 {
        sum += term / (2 * n + 1) as f32;
        term *= t2;
    }
    exp as f32 * core::f32::consts::LN_2 + 2.0 * sum
}
fn exp_f32(x: f32) -> f32 {
    let k = (x / core::f32::consts::LN_2) as i32;
    let r = x - k as f32 * core::f32::consts::LN_2;
    let mut sum = 1.0f32;
    let mut term = 1.0f32;
    for n in 1..14 {
        term *= r / n as f32;
        sum += term;
    }
    sum * f32::from_bits(((k + 127) as u32) << 23)
}
fn powf_f32(base: f32, exp: f32) -> f32 {
    if base <= 0.0 {
        return 0.0;
    }
    exp_f32(exp * ln_f32(base))
}

fn trim(mut s: &[u8]) -> &[u8] {
    while s.first().is_some_and(|b| b.is_ascii_whitespace()) {
        s = &s[1..];
    }
    while s.last().is_some_and(|b| b.is_ascii_whitespace()) {
        s = &s[..s.len() - 1];
    }
    s
}
fn lower(s: &[u8]) -> Vec<u8> {
    s.iter().map(|b| b.to_ascii_lowercase()).collect()
}

/// `Key_KeynumToString` (cl_retained.c:1049-1078): printable
/// ASCII as itself except quote and semicolon, then the
/// keynames table, then the hex fallback with C's nibble
/// arithmetic, quirk included for keys above 255.
pub fn keynum_to_string(keynum: i32) -> Vec<u8> {
    if keynum == -1 {
        return b"<KEY NOT FOUND>".to_vec();
    }
    if !(0..372).contains(&keynum) {
        return b"<OUT OF RANGE>".to_vec();
    }
    if keynum > 32 && keynum < 127 && keynum != b'"' as i32 && keynum != b';' as i32 {
        return alloc::vec![keynum as u8];
    }
    for &(num, name) in KEYNAMES {
        if num == keynum {
            return name.as_bytes().to_vec();
        }
    }
    let i = keynum >> 4;
    let j = keynum & 15;
    let hi = if i > 9 {
        (i - 10) as u8 + b'a'
    } else {
        i as u8 + b'0'
    };
    let lo = if j > 9 {
        (j - 10) as u8 + b'a'
    } else {
        j as u8 + b'0'
    };
    alloc::vec![b'0', b'x', hi, lo]
}

/// `Key_StringToKeynum` (cl_keys.c:833): one character is its own
/// lowercased byte, then a `0x` hex number, then a key name in any
/// case.
pub fn key_for_name(name: &[u8]) -> Option<i32> {
    if let [byte] = name {
        return Some(i32::from(byte.to_ascii_lowercase()));
    }
    let hex = name
        .strip_prefix(b"0x")
        .and_then(|digits| core::str::from_utf8(digits).ok())
        .filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|digits| i32::from_str_radix(digits, 16).ok())
        .filter(|key| (0..MAX_KEYS as i32).contains(key));
    hex.or_else(|| {
        KEYNAMES
            .iter()
            .find(|(_, known)| known.as_bytes().eq_ignore_ascii_case(name))
            .map(|&(key, _)| key)
    })
}

/// keynames (cl_retained.c:226-475) with keycodes.h values,
/// generated once and pinned by test below.
pub const KEYNAMES: &[(i32, &str)] = &[
    (9, "TAB"),
    (13, "ENTER"),
    (27, "ESCAPE"),
    (32, "SPACE"),
    (127, "BACKSPACE"),
    (132, "UPARROW"),
    (133, "DOWNARROW"),
    (134, "LEFTARROW"),
    (135, "RIGHTARROW"),
    (136, "ALT"),
    (137, "CTRL"),
    (138, "SHIFT"),
    (128, "COMMAND"),
    (129, "CAPSLOCK"),
    (145, "F1"),
    (146, "F2"),
    (147, "F3"),
    (148, "F4"),
    (149, "F5"),
    (150, "F6"),
    (151, "F7"),
    (152, "F8"),
    (153, "F9"),
    (154, "F10"),
    (155, "F11"),
    (156, "F12"),
    (157, "F13"),
    (158, "F14"),
    (159, "F15"),
    (139, "INS"),
    (140, "DEL"),
    (141, "PGDN"),
    (142, "PGUP"),
    (143, "HOME"),
    (144, "END"),
    (178, "MOUSE1"),
    (179, "MOUSE2"),
    (180, "MOUSE3"),
    (181, "MOUSE4"),
    (182, "MOUSE5"),
    (184, "MWHEELUP"),
    (183, "MWHEELDOWN"),
    (185, "JOY1"),
    (186, "JOY2"),
    (187, "JOY3"),
    (188, "JOY4"),
    (189, "JOY5"),
    (190, "JOY6"),
    (191, "JOY7"),
    (192, "JOY8"),
    (193, "JOY9"),
    (194, "JOY10"),
    (195, "JOY11"),
    (196, "JOY12"),
    (197, "JOY13"),
    (198, "JOY14"),
    (199, "JOY15"),
    (200, "JOY16"),
    (201, "JOY17"),
    (202, "JOY18"),
    (203, "JOY19"),
    (204, "JOY20"),
    (205, "JOY21"),
    (206, "JOY22"),
    (207, "JOY23"),
    (208, "JOY24"),
    (209, "JOY25"),
    (210, "JOY26"),
    (211, "JOY27"),
    (212, "JOY28"),
    (213, "JOY29"),
    (214, "JOY30"),
    (215, "JOY31"),
    (216, "JOY32"),
    (217, "AUX1"),
    (218, "AUX2"),
    (219, "AUX3"),
    (220, "AUX4"),
    (221, "AUX5"),
    (222, "AUX6"),
    (223, "AUX7"),
    (224, "AUX8"),
    (225, "AUX9"),
    (226, "AUX10"),
    (227, "AUX11"),
    (228, "AUX12"),
    (229, "AUX13"),
    (230, "AUX14"),
    (231, "AUX15"),
    (232, "AUX16"),
    (160, "KP_HOME"),
    (161, "KP_UPARROW"),
    (162, "KP_PGUP"),
    (163, "KP_LEFTARROW"),
    (164, "KP_5"),
    (165, "KP_RIGHTARROW"),
    (166, "KP_END"),
    (167, "KP_DOWNARROW"),
    (168, "KP_PGDN"),
    (169, "KP_ENTER"),
    (170, "KP_INS"),
    (171, "KP_DEL"),
    (172, "KP_SLASH"),
    (173, "KP_MINUS"),
    (174, "KP_PLUS"),
    (175, "KP_NUMLOCK"),
    (176, "KP_STAR"),
    (177, "KP_EQUALS"),
    (131, "PAUSE"),
    (59, "SEMICOLON"),
    (233, "WORLD_0"),
    (234, "WORLD_1"),
    (235, "WORLD_2"),
    (236, "WORLD_3"),
    (237, "WORLD_4"),
    (238, "WORLD_5"),
    (239, "WORLD_6"),
    (240, "WORLD_7"),
    (241, "WORLD_8"),
    (242, "WORLD_9"),
    (243, "WORLD_10"),
    (244, "WORLD_11"),
    (245, "WORLD_12"),
    (246, "WORLD_13"),
    (247, "WORLD_14"),
    (248, "WORLD_15"),
    (249, "WORLD_16"),
    (250, "WORLD_17"),
    (251, "WORLD_18"),
    (252, "WORLD_19"),
    (253, "WORLD_20"),
    (254, "WORLD_21"),
    (255, "WORLD_22"),
    (256, "WORLD_23"),
    (257, "WORLD_24"),
    (258, "WORLD_25"),
    (259, "WORLD_26"),
    (260, "WORLD_27"),
    (261, "WORLD_28"),
    (262, "WORLD_29"),
    (263, "WORLD_30"),
    (264, "WORLD_31"),
    (265, "WORLD_32"),
    (266, "WORLD_33"),
    (267, "WORLD_34"),
    (268, "WORLD_35"),
    (269, "WORLD_36"),
    (270, "WORLD_37"),
    (271, "WORLD_38"),
    (272, "WORLD_39"),
    (273, "WORLD_40"),
    (274, "WORLD_41"),
    (275, "WORLD_42"),
    (276, "WORLD_43"),
    (277, "WORLD_44"),
    (278, "WORLD_45"),
    (279, "WORLD_46"),
    (280, "WORLD_47"),
    (281, "WORLD_48"),
    (282, "WORLD_49"),
    (283, "WORLD_50"),
    (284, "WORLD_51"),
    (285, "WORLD_52"),
    (286, "WORLD_53"),
    (287, "WORLD_54"),
    (288, "WORLD_55"),
    (289, "WORLD_56"),
    (290, "WORLD_57"),
    (291, "WORLD_58"),
    (292, "WORLD_59"),
    (293, "WORLD_60"),
    (294, "WORLD_61"),
    (295, "WORLD_62"),
    (296, "WORLD_63"),
    (297, "WORLD_64"),
    (298, "WORLD_65"),
    (299, "WORLD_66"),
    (300, "WORLD_67"),
    (301, "WORLD_68"),
    (302, "WORLD_69"),
    (303, "WORLD_70"),
    (304, "WORLD_71"),
    (305, "WORLD_72"),
    (306, "WORLD_73"),
    (307, "WORLD_74"),
    (308, "WORLD_75"),
    (309, "WORLD_76"),
    (310, "WORLD_77"),
    (311, "WORLD_78"),
    (312, "WORLD_79"),
    (313, "WORLD_80"),
    (314, "WORLD_81"),
    (315, "WORLD_82"),
    (316, "WORLD_83"),
    (317, "WORLD_84"),
    (318, "WORLD_85"),
    (319, "WORLD_86"),
    (320, "WORLD_87"),
    (321, "WORLD_88"),
    (322, "WORLD_89"),
    (323, "WORLD_90"),
    (324, "WORLD_91"),
    (325, "WORLD_92"),
    (326, "WORLD_93"),
    (327, "WORLD_94"),
    (328, "WORLD_95"),
    (329, "WINDOWS"),
    (330, "COMPOSE"),
    (331, "MODE"),
    (332, "HELP"),
    (333, "PRINT"),
    (334, "SYSREQ"),
    (335, "SCROLLOCK"),
    (336, "BREAK"),
    (337, "MENU"),
    (130, "POWER"),
    (338, "EURO"),
    (339, "UNDO"),
    (340, "PAD0_A"),
    (341, "PAD0_B"),
    (342, "PAD0_X"),
    (343, "PAD0_Y"),
    (344, "PAD0_BACK"),
    (345, "PAD0_GUIDE"),
    (346, "PAD0_START"),
    (347, "PAD0_LEFTSTICK_CLICK"),
    (348, "PAD0_RIGHTSTICK_CLICK"),
    (349, "PAD0_LEFTSHOULDER"),
    (350, "PAD0_RIGHTSHOULDER"),
    (351, "PAD0_DPAD_UP"),
    (352, "PAD0_DPAD_DOWN"),
    (353, "PAD0_DPAD_LEFT"),
    (354, "PAD0_DPAD_RIGHT"),
    (355, "PAD0_LEFTSTICK_LEFT"),
    (356, "PAD0_LEFTSTICK_RIGHT"),
    (357, "PAD0_LEFTSTICK_UP"),
    (358, "PAD0_LEFTSTICK_DOWN"),
    (359, "PAD0_RIGHTSTICK_LEFT"),
    (360, "PAD0_RIGHTSTICK_RIGHT"),
    (361, "PAD0_RIGHTSTICK_UP"),
    (362, "PAD0_RIGHTSTICK_DOWN"),
    (363, "PAD0_LEFTTRIGGER"),
    (364, "PAD0_RIGHTTRIGGER"),
    (365, "PAD0_MISC1"),
    (366, "PAD0_PADDLE1"),
    (367, "PAD0_PADDLE2"),
    (368, "PAD0_PADDLE3"),
    (369, "PAD0_PADDLE4"),
    (370, "PAD0_TOUCHPAD"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientSettings, Effect};
    use netcode::transport::{EndpointFacts, EndpointId, IpFacts, Locality};

    fn active_core() -> ClientCore {
        let mut core = ClientCore::new(ClientSettings {
            qport: 27961,
            ..ClientSettings::default()
        });
        core.state = SessionState::Active;
        core.server = Some(EndpointId(1));
        core.server_facts = Some(EndpointFacts {
            id: EndpointId(1),
            display: b"203.0.113.1:27960".to_vec(),
            locality: Locality::Remote,
            ip: Some(IpFacts::V4 {
                address: [203, 0, 113, 1],
                port: 27960,
            }),
        });
        core.challenge = 42;
        core.server_id = 7;
        core.checksum_feed = 99;
        core.server_time_ms = 10_000;
        core.snap.summary.valid = true;
        core.snap.summary.message_num = 3;
        core.server_message_sequence = 3;
        core
    }
    fn sends(e: &Effects) -> Vec<Vec<u8>> {
        e.effects
            .iter()
            .filter_map(|x| match x {
                Effect::Send { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn scripted_input_cmd_and_packet_bytes() {
        let mut core = active_core();
        core.set_binding(b'w' as i32, b"+forward");
        core.set_binding(200, b"+attack");
        core.key_event(b'w' as i32, true, 1000);
        core.key_event(200, true, 1000);
        core.mouse_event(10, -5);
        core.input.old_frame_time_ms = 1000;
        let cmd = core.make_usercmd(1050).unwrap();
        assert_eq!(cmd.forward, 127);
        assert_eq!(cmd.buttons & 1, 1);
        assert_eq!(cmd.buttons & BUTTON_ANY, BUTTON_ANY);
        // yaw -= 0.022*10*5 = -1.1deg; pitch += 0.022*-5*5=-0.55
        assert_eq!(cmd.angles[1], angle_to_short(-1.1));
        assert_eq!(cmd.angles[0], angle_to_short(-0.55));
        core.add_reliable_command(b"say hi", false);
        let packets = sends(&core.write_packet());
        assert_eq!(packets.len(), 1);
        // Decode payload after channel header via server wire reader
        // shape: header longs, reliable, clc_move, count, delta cmd.
        let p = &packets[0];
        // channel: seq(4)+qport(2)+checksum(4)=10, then Huffman
        // payload: serverId, messageSeq, commandSeq, reliable, move.
        let mut r = netcode::Reader {
            data: &p[10..],
            framing: netcode::Framing::Compressed,
            bit: 0,
            position: 0,
        };
        assert_eq!(r.take(32), 7);
        assert_eq!(r.take(32), 3);
        assert_eq!(r.take(32), 0);
        assert_eq!(r.take(8), 4); // clc_clientCommand
        assert_eq!(r.take(32), 1);
        assert_eq!(
            r.text(netcode::TextEnd::Terminator).collect::<Vec<_>>(),
            b"say hi"
        );
        assert_eq!(r.take(8), 2); // clc_move
        assert_eq!(r.take(8), 1); // count
        let key = 99 ^ 3 ^ netcode::command::text_key(b"");
        let decoded = netcode::command::read(&mut r, key, &abi::UserCmd::default());
        assert_eq!(decoded.server_time, 10_000);
        assert_eq!(decoded.forward, 127);
        assert_eq!(decoded.buttons & 1, 1);
        // Deterministic: same script on fresh core, identical bytes.
        let mut core2 = active_core();
        core2.set_binding(b'w' as i32, b"+forward");
        core2.set_binding(200, b"+attack");
        core2.key_event(b'w' as i32, true, 1000);
        core2.key_event(200, true, 1000);
        core2.mouse_event(10, -5);
        core2.input.old_frame_time_ms = 1000;
        core2.make_usercmd(1050).unwrap();
        core2.add_reliable_command(b"say hi", false);
        assert_eq!(sends(&core2.write_packet()), packets);
    }

    #[test]
    fn write_packet_matches_c_derived_fixture() {
        // Expected bytes derived from the C algorithm, not from
        // this writer: a native driver linked engine msg.c +
        // huffman.c and replayed CL_WritePacket (cl_input.c:743)
        // for serverId 7, serverMessageSequence 3,
        // serverCommandSequence 0, one unacknowledged reliable
        // command (clc_clientCommand 4, seq 1, "say hi"), clc_move
        // (2) count 1, key = checksumFeed 99 ^ messageSequence 3 ^
        // MSG_HashKey("", 32) = 96 (cl_input.c:868-870, msg.c:558),
        // MSG_WriteDeltaUsercmdKey (msg.c:646) from the null cmd to
        // {serverTime 10000, angles 100/-200/0, forward 127,
        // right -10, up 5, buttons 0x123, weapon 3}, then the
        // clc_EOF byte CL_Netchan_Transmit appends
        // (cl_net_chan.c:152-160). Netchan header: sequence 1,
        // qport 27961, checksum challenge 42 ^ 1 * 42 = 0. C cursize
        // was 31 payload bytes (bit 240, trailing zero byte).
        let expected: &[u8] = &[
            0x01, 0x00, 0x00, 0x00, 0x39, 0x6d, 0x00, 0x00, 0x00, 0x00, 0xbf, 0xca, 0x56, 0x55,
            0x43, 0xb7, 0x9a, 0xc7, 0x13, 0x7e, 0x73, 0x28, 0x22, 0xb7, 0x52, 0xf3, 0x7a, 0x77,
            0xcd, 0xef, 0xd9, 0x9b, 0xac, 0x06, 0x04, 0x5e, 0xbb, 0xe1, 0x79, 0x11, 0x00,
        ];
        let mut core = active_core();
        core.inject_usercmd(UserCmd {
            server_time_ms: 10_000,
            angles: [100, -200, 0],
            buttons: 0x123,
            weapon: 3,
            forward: 127,
            right: -10,
            up: 5,
        });
        core.add_reliable_command(b"say hi", false);
        let packets = sends(&core.write_packet());
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].as_slice(), expected);
    }

    #[test]
    fn partial_frame_and_two_key_button() {
        let mut core = active_core();
        core.input.old_frame_time_ms = 1000;
        core.input_action_down(InputAction::Forward, Some(1), 1025);
        core.input_action_down(InputAction::Forward, Some(2), 1030);
        core.input_action_up(InputAction::Forward, Some(1), 1040);
        // still held by key2; frame 1000..1050, down 25ms of 50 = half
        let cmd = core.make_usercmd(1050).unwrap();
        assert_eq!(cmd.forward, 63); // 127*0.5 truncated
        core.input_action_up(InputAction::Forward, Some(2), 1060);
        core.input_action_up(InputAction::Forward, Some(2), 1060);
    }

    #[test]
    fn packetdup_maxpackets_and_reliable_overflow() {
        let mut core = active_core();
        core.settings.packet_dup = 1;
        for i in 0..4 {
            core.server_time_ms = 10_000 + i * 50;
            core.make_usercmd(1000 + i * 50).unwrap();
            core.realtime_ms = 1000 + i * 50;
            sends(&core.write_packet());
        }
        // packetdup 1: next packet resends previous packet's cmd
        // plus the new one: count 2 after one more command.
        core.make_usercmd(1200).unwrap();
        let (count, overflow) = core.packet_usercmd_count();
        assert_eq!((count, overflow), (2, false));
        core.settings.packet_dup = 99;
        let _ = core.packet_usercmd_count();
        assert_eq!(core.settings.packet_dup, 5);
        core.settings.max_packets = 1;
        assert!(!core.ready_to_send_packet(1200) || core.settings.max_packets == 15);
        assert_eq!(core.settings.max_packets, 15);
        // Reliable overflow wording.
        let mut core = active_core();
        for _ in 0..64 {
            core.add_reliable_command(b"x", false);
        }
        let e = core.add_reliable_command(b"y", false);
        assert!(
            matches!(&e.effects[0], Effect::Error { code: 1, reason } if reason == b"Client command overflow")
        );
        // disconnect still allowed one extra.
        let e = core.add_reliable_command(b"disconnect", true);
        assert!(e.effects.is_empty());
    }

    #[test]
    fn joystick_mouse_filter_and_inject() {
        let mut core = active_core();
        core.settings.mouse_filter = true;
        core.mouse_event(10, 0);
        let _ = core.make_usercmd(1050).unwrap();
        core.mouse_event(20, 0);
        let cmd = core.make_usercmd(1100).unwrap();
        // filtered mx=(10+20)/2=15, yaw -= .022*15*5=1.65 more
        assert!(cmd.angles[1] > 0); // negative angle wraps in short
        core.joystick_event(0, 100);
        core.joystick_event(1, -100);
        let cmd = core.make_usercmd(1150).unwrap();
        assert_eq!(cmd.right, 25); // j_side .25*100
        assert_eq!(cmd.forward, 25); // j_forward -.25*-100
        let bad = core.joystick_event(99, 1);
        assert!(matches!(&bad.effects[0], Effect::Error { .. }));
        // cbot injection enters same ring.
        let injected = UserCmd {
            server_time_ms: 20_000,
            forward: 127,
            buttons: 1,
            ..UserCmd::default()
        };
        assert_eq!(core.inject_usercmd(injected), Step::Done);
        assert_eq!(core.cmd_at(core.cmd_number), injected);
        let packets = sends(&core.write_packet());
        assert_eq!(packets.len(), 1);
    }

    #[test]
    fn queued_cbot_intent_replaces_sampling_once() {
        let mut core = active_core();
        core.server_time_ms = 12_345;
        core.input_action_down(InputAction::Forward, Some(1), 1000);
        core.queue_injected_usercmd(Some(InjectedCmd {
            view_angles: [10.0, -20.0, 0.0],
            buttons: 1,
            weapon: 7,
            forward: 127,
            right: -5,
            up: 3,
        }));
        let cmd = core.make_usercmd(1050).unwrap();
        assert_eq!(cmd.server_time_ms, 12_345);
        assert_eq!(cmd.weapon, 7);
        assert_eq!(
            (cmd.forward, cmd.right, cmd.up, cmd.buttons),
            (127, -5, 3, 1)
        );
        assert_eq!(core.input.view_angles, [10.0, -20.0, 0.0]);
        assert_eq!(core.cmd_at(core.cmd_number), cmd);
        // Consumed once: the next cmd samples input again, and a
        // cleared queue never injects.
        core.queue_injected_usercmd(None);
        let next = core.make_usercmd(1100).unwrap();
        assert_ne!(next.weapon, 7);
    }

    #[test]
    fn prediction_timing_loss_latency_samples() {
        let mut core = active_core();
        core.snap.summary.server_time_ms = 10_000;
        core.first_snapshot_timing(9_900);
        assert_eq!(core.prediction.server_time_delta, 100);
        core.new_snapshots = true;
        core.snap.summary.server_time_ms = 10_050;
        core.prediction_server_time(9_960);
        // extrapolated (9960+100>=10045) then adjust: delta 90,
        // deltaDelta 10 slow drift, extrapolated -> -2.
        assert_eq!(core.prediction.server_time_delta, 98);
        assert_eq!(core.server_time_ms, 10_060);
        // Loss burst: no new snapshot, time never flows backwards.
        core.settings.time_nudge = 30;
        core.prediction_server_time(9_970);
        assert_eq!(core.server_time_ms, 10_060);
        // Reset on >500 jump.
        core.new_snapshots = true;
        core.snap.summary.server_time_ms = 12_000;
        core.adjust_time_delta(10_000);
        assert_eq!(core.prediction.server_time_delta, 2000);
    }

    #[test]
    fn a_local_pause_holds_the_client_clock() {
        let mut core = active_core();
        core.snap.summary.server_time_ms = 10_000;
        core.first_snapshot_timing(9_900);
        core.set_cgame_time(9_950);
        let held = core.server_time_ms;
        core.settings.local_server = true;
        core.input.paused = true;
        core.set_cgame_time(19_000);
        core.input.paused = false;
        core.set_cgame_time(19_016);
        // One frame later than before the pause, not nine seconds.
        assert_eq!(core.server_time_ms, held + 16);
    }

    #[test]
    fn binding_catcher_and_talk_any() {
        let mut core = active_core();
        core.set_binding(b'w' as i32, b"+forward; say hi");
        let e = core.key_event(b'w' as i32, true, 100);
        assert!(core.action_active(InputAction::Forward));
        assert!(
            e.effects
                .iter()
                .any(|x| matches!(x, Effect::Command{line} if line==b"say hi\n"))
        );
        // A button the engine does not own runs as a command
        // too, with the key and time appended, on both edges.
        core.set_binding(180, b"+zoom");
        for (down, line) in [(true, &b"+zoom 180 120\n"[..]), (false, b"-zoom 180 120\n")] {
            assert_eq!(
                core.key_event(180, down, 120).effects,
                [Effect::Command {
                    line: line.to_vec()
                }]
            );
        }
        // default.cfg binds ESCAPE to togglemenu; the engine
        // handles the key itself, so the binding never runs.
        core.set_binding(27, b"togglemenu");
        for catcher in [0, KEYCATCH_UI] {
            core.input.catcher = catcher;
            assert!(core.key_event(27, true, 130).effects.is_empty());
            assert!(core.key_event(27, false, 130).effects.is_empty());
        }
        core.input.catcher = 0;
        core.set_key_catcher(KEYCATCH_UI, 200);
        assert!(!core.action_active(InputAction::Forward));
        let cmd = core.make_usercmd(250).unwrap();
        assert_eq!(cmd.buttons & BUTTON_TALK, BUTTON_TALK);
        assert_eq!(cmd.buttons & BUTTON_ANY, 0);
    }

    #[test]
    fn pad_and_console_keys_bind_and_fire() {
        // keycodes.h tail: 355 last stick-direction key kept under
        // the old 356 bound, 363/364 pad triggers, 371 K_CONSOLE.
        // 372 is MAX_KEYS itself and stays rejected.
        let mut core = active_core();
        for key in [355, 363, 364, 371] {
            core.set_binding(key, b"+attack");
            assert_eq!(core.binding(key), b"+attack", "key {key}");
        }
        core.set_binding(372, b"+attack");
        assert_eq!(core.binding(372), b"");

        core.key_event(363, true, 100);
        assert!(core.input.keys_down[363]);
        assert_eq!(core.input.any_key_down, 1);
        core.key_event(363, false, 116);
        assert!(!core.input.keys_down[363]);
        assert_eq!(core.input.any_key_down, 0);

        core.key_event(364, true, 132);
        assert!(core.input.keys_down[364]);
        core.clear_key_states(148);
        assert!(!core.input.keys_down[364]);
        assert_eq!(core.input.any_key_down, 0);

        let before = core.input.clone();
        let e = core.key_event(372, true, 164);
        assert!(e.effects.is_empty());
        assert_eq!(core.input, before);
    }
}
