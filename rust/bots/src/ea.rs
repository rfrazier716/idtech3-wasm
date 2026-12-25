//! Elementary actions: the per-client input accumulator.
//!
//! Ported from `engine/code/botlib/be_ea.c` / `be_ea.h`, with
//! `bot_input_t` and the `ACTION_*` flags from `botlib.h`.
//!
//! Botlib never emits `usercmd_t`s. Decision code calls the
//! `EA_*` functions, which accumulate into a `bot_input_t`; the
//! game/server side converts that to a usercmd (botlib.h:106,
//! "the bot input, will be converted to a usercmd_t"). That
//! conversion is not botlib's and is not here: [`BotInput`] is
//! the usercmd-shaped output this module produces.
//!
//! Two kinds of elementary action (be_ea.h:38-63):
//! - Regular actions accumulate into [`BotInput`] via
//!   [`ElementaryActions`] (one instance per client, replacing
//!   C's `botinputs[client]` array, be_ea.c:43).
//! - Client-command actions (`EA_Say`, `EA_Command`, ...) fired
//!   `botimport.BotClientCommand` immediately in C. Here they
//!   return a [`ClientCommand`] string for the caller to send,
//!   byte-identical to C's `va(...)` formatting.

use alloc::format;
use alloc::string::String;

use crate::Vec3;

// Action flags, `ACTION_*` (botlib.h:82-103). Note the gaps:
// 0x04, 0x40, 0x400, ... are unassigned in C.
pub const ACTION_ATTACK: i32 = 0x0000_0001;
pub const ACTION_USE: i32 = 0x0000_0002;
pub const ACTION_RESPAWN: i32 = 0x0000_0008;
pub const ACTION_JUMP: i32 = 0x0000_0010;
pub const ACTION_MOVEUP: i32 = 0x0000_0020;
pub const ACTION_CROUCH: i32 = 0x0000_0080;
pub const ACTION_MOVEDOWN: i32 = 0x0000_0100;
pub const ACTION_MOVEFORWARD: i32 = 0x0000_0200;
pub const ACTION_MOVEBACK: i32 = 0x0000_0800;
pub const ACTION_MOVELEFT: i32 = 0x0000_1000;
pub const ACTION_MOVERIGHT: i32 = 0x0000_2000;
pub const ACTION_DELAYEDJUMP: i32 = 0x0000_8000;
pub const ACTION_TALK: i32 = 0x0001_0000;
pub const ACTION_GESTURE: i32 = 0x0002_0000;
pub const ACTION_WALK: i32 = 0x0008_0000;
pub const ACTION_AFFIRMATIVE: i32 = 0x0010_0000;
pub const ACTION_NEGATIVE: i32 = 0x0020_0000;
pub const ACTION_GETFLAG: i32 = 0x0080_0000;
pub const ACTION_GUARDBASE: i32 = 0x0100_0000;
pub const ACTION_PATROL: i32 = 0x0200_0000;
pub const ACTION_FOLLOWME: i32 = 0x0800_0000;
/// Internal: set by reset when the previous frame jumped, so a
/// held jump does not re-trigger (be_ea.c:215-255,438-456).
pub const ACTION_JUMPEDLASTFRAME: i32 = 0x1000_0000;

/// `MAX_USERMOVE` (be_ea.c:41): `EA_Move` speed cap.
pub const MAX_USERMOVE: f32 = 400.0;

/// `bot_input_t` (botlib.h:107-115): the accumulated elementary
/// actions for one think, converted to a `usercmd_t` outside
/// botlib.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BotInput {
    /// Time since last output, seconds. Set by `get_input`, not
    /// accumulated (be_ea.c:424-436).
    pub thinktime: f32,
    /// Movement direction (not necessarily normalized; `EA_Move`
    /// copies it verbatim, be_ea.c:383-399).
    pub dir: Vec3,
    /// Speed in `[0, 400]` per the header comment, though
    /// `EA_Move` actually clamps to `[-400, 400]`
    /// (be_ea.c:393-394).
    pub speed: f32,
    /// View angles `[pitch, yaw, roll]` degrees.
    pub viewangles: Vec3,
    /// `ACTION_*` bitmask.
    pub actionflags: i32,
    /// Weapon index to use (game weapon numbering; set by
    /// `select_weapon`, be_ea.c:145-157).
    pub weapon: i32,
}

/// A client command string for the caller to send through the
/// equivalent of `botimport.BotClientCommand(client, cmd)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientCommand(pub String);

/// Per-client elementary-action accumulator: one `bot_input_t`
/// plus the `EA_*` mutators. C indexed a global array by client
/// (`botinputs[client]`, allocated in `EA_Setup`, be_ea.c:458-469);
/// the caller owns one of these per client instead. Setup and
/// shutdown have no equivalent: construction is `default()`,
/// and C's cleared-hunk allocation means a fresh accumulator is
/// all-zero, as here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ElementaryActions {
    input: BotInput,
}

impl ElementaryActions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current accumulated input, without stamping thinktime.
    /// (`EA_GetInput` is [`Self::get_input`].)
    pub fn input(&self) -> BotInput {
        self.input
    }

    // -- Client-command actions (be_ea.c:51-143) -----------------
    // These do not touch the accumulator; they return the exact
    // command string C passed to BotClientCommand.

    /// `EA_Say` (be_ea.c:51-55): `say <str>`.
    pub fn say(&self, text: &str) -> ClientCommand {
        ClientCommand(format!("say {text}"))
    }

    /// `EA_SayTeam` (be_ea.c:61-65): `say_team <str>`.
    pub fn say_team(&self, text: &str) -> ClientCommand {
        ClientCommand(format!("say_team {text}"))
    }

    /// `EA_Tell` (be_ea.c:71-75): `tell <clientto>, <str>`.
    /// QUIRK: C's format has a comma after the client number
    /// (`"tell %d, %s"`); preserved. Not declared in be_ea.h.
    pub fn tell(&self, clientto: i32, text: &str) -> ClientCommand {
        ClientCommand(format!("tell {clientto}, {text}"))
    }

    /// `EA_UseItem` (be_ea.c:81-85): `use <item>`.
    /// Not declared in be_ea.h.
    pub fn use_item(&self, item: &str) -> ClientCommand {
        ClientCommand(format!("use {item}"))
    }

    /// `EA_DropItem` (be_ea.c:91-95): `drop <item>`.
    /// Not declared in be_ea.h.
    pub fn drop_item(&self, item: &str) -> ClientCommand {
        ClientCommand(format!("drop {item}"))
    }

    /// `EA_UseInv` (be_ea.c:101-105): `invuse <inv>`.
    /// Not declared in be_ea.h.
    pub fn use_inv(&self, inv: &str) -> ClientCommand {
        ClientCommand(format!("invuse {inv}"))
    }

    /// `EA_DropInv` (be_ea.c:111-115): `invdrop <inv>`.
    /// Not declared in be_ea.h.
    pub fn drop_inv(&self, inv: &str) -> ClientCommand {
        ClientCommand(format!("invdrop {inv}"))
    }

    /// `EA_Command` (be_ea.c:135-139): the command verbatim.
    pub fn command(&self, command: &str) -> ClientCommand {
        ClientCommand(String::from(command))
    }

    // -- Regular accumulating actions (be_ea.c:121-413) ----------

    /// `EA_Gesture` (be_ea.c:121-129).
    pub fn gesture(&mut self) {
        self.input.actionflags |= ACTION_GESTURE;
    }

    /// `EA_SelectWeapon` (be_ea.c:145-157): plain assignment,
    /// last call wins.
    pub fn select_weapon(&mut self, weapon: i32) {
        self.input.weapon = weapon;
    }

    /// `EA_Attack` (be_ea.c:159-167).
    pub fn attack(&mut self) {
        self.input.actionflags |= ACTION_ATTACK;
    }

    /// `EA_Talk` (be_ea.c:173-181).
    pub fn talk(&mut self) {
        self.input.actionflags |= ACTION_TALK;
    }

    /// `EA_Use` (be_ea.c:187-195).
    pub fn use_(&mut self) {
        self.input.actionflags |= ACTION_USE;
    }

    /// `EA_Respawn` (be_ea.c:201-209).
    pub fn respawn(&mut self) {
        self.input.actionflags |= ACTION_RESPAWN;
    }

    /// `EA_Jump` (be_ea.c:215-230): suppressed (and actively
    /// cleared) if the bot jumped last frame, so jump cannot
    /// be held across thinks.
    pub fn jump(&mut self) {
        if self.input.actionflags & ACTION_JUMPEDLASTFRAME != 0 {
            self.input.actionflags &= !ACTION_JUMP;
        } else {
            self.input.actionflags |= ACTION_JUMP;
        }
    }

    /// `EA_DelayedJump` (be_ea.c:236-251): same last-frame
    /// suppression as [`Self::jump`], on `ACTION_DELAYEDJUMP`.
    /// NOTE: reset only records `ACTION_JUMP` for next frame
    /// (be_ea.c:450), so a delayed jump does not suppress the
    /// following think's jump.
    pub fn delayed_jump(&mut self) {
        if self.input.actionflags & ACTION_JUMPEDLASTFRAME != 0 {
            self.input.actionflags &= !ACTION_DELAYEDJUMP;
        } else {
            self.input.actionflags |= ACTION_DELAYEDJUMP;
        }
    }

    /// `EA_Crouch` (be_ea.c:257-265).
    pub fn crouch(&mut self) {
        self.input.actionflags |= ACTION_CROUCH;
    }

    /// `EA_Walk` (be_ea.c:271-279).
    pub fn walk(&mut self) {
        self.input.actionflags |= ACTION_WALK;
    }

    /// `EA_Action` (be_ea.c:285-293): OR arbitrary `ACTION_*`
    /// bits (affirmative/negative/getflag/... have no dedicated
    /// EA function and go through here).
    pub fn action(&mut self, action: i32) {
        self.input.actionflags |= action;
    }

    /// `EA_MoveUp` (be_ea.c:299-307).
    pub fn move_up(&mut self) {
        self.input.actionflags |= ACTION_MOVEUP;
    }

    /// `EA_MoveDown` (be_ea.c:313-321).
    pub fn move_down(&mut self) {
        self.input.actionflags |= ACTION_MOVEDOWN;
    }

    /// `EA_MoveForward` (be_ea.c:327-335).
    pub fn move_forward(&mut self) {
        self.input.actionflags |= ACTION_MOVEFORWARD;
    }

    /// `EA_MoveBack` (be_ea.c:341-349).
    pub fn move_back(&mut self) {
        self.input.actionflags |= ACTION_MOVEBACK;
    }

    /// `EA_MoveLeft` (be_ea.c:355-363).
    pub fn move_left(&mut self) {
        self.input.actionflags |= ACTION_MOVELEFT;
    }

    /// `EA_MoveRight` (be_ea.c:369-377).
    pub fn move_right(&mut self) {
        self.input.actionflags |= ACTION_MOVERIGHT;
    }

    /// `EA_Move` (be_ea.c:383-399): copy direction verbatim
    /// (not normalized), clamp speed to `[-MAX_USERMOVE,
    /// MAX_USERMOVE]`. Last call wins.
    pub fn move_(&mut self, dir: Vec3, speed: f32) {
        self.input.dir = dir;
        self.input.speed = speed.clamp(-MAX_USERMOVE, MAX_USERMOVE);
    }

    /// `EA_View` (be_ea.c:401-413): copy view angles verbatim.
    /// Last call wins.
    pub fn view(&mut self, viewangles: Vec3) {
        self.input.viewangles = viewangles;
    }

    /// `EA_EndRegular` (be_ea.c:415-418): a no-op in C (empty
    /// body). Kept so call sites port mechanically.
    pub fn end_regular(&mut self, _thinktime: f32) {}

    /// `EA_GetInput` (be_ea.c:424-436): stamp thinktime into
    /// the accumulator and return a copy of the whole input.
    /// Does not reset; the caller calls [`Self::reset_input`]
    /// for the next think.
    pub fn get_input(&mut self, thinktime: f32) -> BotInput {
        self.input.thinktime = thinktime;
        self.input
    }

    /// `EA_ResetInput` (be_ea.c:438-456): clear thinktime,
    /// direction, speed and action flags for the next think,
    /// remembering whether this think jumped.
    /// QUIRK: `viewangles` and `weapon` are NOT cleared, so
    /// they persist across thinks until overwritten.
    pub fn reset_input(&mut self) {
        self.input.thinktime = 0.0;
        self.input.dir = [0.0; 3];
        self.input.speed = 0.0;
        let jumped = self.input.actionflags & ACTION_JUMP != 0;
        self.input.actionflags = 0;
        if jumped {
            self.input.actionflags |= ACTION_JUMPEDLASTFRAME;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_accumulator_is_zeroed() {
        // EA_Setup cleared hunk memory (be_ea.c:458-469).
        let ea = ElementaryActions::new();
        assert_eq!(ea.input(), BotInput::default());
    }

    #[test]
    fn action_flags_accumulate() {
        // be_ea.c:121-377: each EA_* ORs its ACTION_* bit
        // (botlib.h:82-103).
        let mut ea = ElementaryActions::new();
        ea.attack();
        ea.use_();
        ea.respawn();
        ea.jump();
        ea.move_up();
        ea.crouch();
        ea.move_down();
        ea.move_forward();
        ea.move_back();
        ea.move_left();
        ea.move_right();
        ea.talk();
        ea.gesture();
        ea.walk();
        let expected = ACTION_ATTACK
            | ACTION_USE
            | ACTION_RESPAWN
            | ACTION_JUMP
            | ACTION_MOVEUP
            | ACTION_CROUCH
            | ACTION_MOVEDOWN
            | ACTION_MOVEFORWARD
            | ACTION_MOVEBACK
            | ACTION_MOVELEFT
            | ACTION_MOVERIGHT
            | ACTION_TALK
            | ACTION_GESTURE
            | ACTION_WALK;
        assert_eq!(ea.input().actionflags, expected);
        // Exact bit values from botlib.h:82-103.
        assert_eq!(ACTION_ATTACK, 0x0000_0001);
        assert_eq!(ACTION_JUMP, 0x0000_0010);
        assert_eq!(ACTION_CROUCH, 0x0000_0080);
        assert_eq!(ACTION_DELAYEDJUMP, 0x0000_8000);
        assert_eq!(ACTION_GESTURE, 0x0002_0000);
        assert_eq!(ACTION_JUMPEDLASTFRAME, 0x1000_0000);
        // Idempotent: setting again changes nothing.
        ea.attack();
        ea.crouch();
        assert_eq!(ea.input().actionflags, expected);
    }

    #[test]
    fn raw_action_bits() {
        // EA_Action (be_ea.c:285-293) carries the flags with no
        // dedicated function.
        let mut ea = ElementaryActions::new();
        ea.action(ACTION_AFFIRMATIVE | ACTION_GETFLAG);
        ea.action(ACTION_NEGATIVE);
        ea.action(ACTION_GUARDBASE | ACTION_PATROL | ACTION_FOLLOWME);
        assert_eq!(
            ea.input().actionflags,
            ACTION_AFFIRMATIVE
                | ACTION_NEGATIVE
                | ACTION_GETFLAG
                | ACTION_GUARDBASE
                | ACTION_PATROL
                | ACTION_FOLLOWME
        );
    }

    #[test]
    fn jump_suppressed_after_jumping_last_frame() {
        // be_ea.c:215-230 + 438-456: jump, reset, jump is
        // suppressed; reset again (no jump recorded), jump works.
        let mut ea = ElementaryActions::new();
        ea.jump();
        assert_ne!(ea.input().actionflags & ACTION_JUMP, 0);
        ea.reset_input();
        assert_eq!(ea.input().actionflags, ACTION_JUMPEDLASTFRAME);
        ea.jump();
        assert_eq!(ea.input().actionflags & ACTION_JUMP, 0);
        ea.delayed_jump();
        assert_eq!(ea.input().actionflags & ACTION_DELAYEDJUMP, 0);
        ea.reset_input();
        assert_eq!(ea.input().actionflags, 0);
        ea.jump();
        assert_ne!(ea.input().actionflags & ACTION_JUMP, 0);
    }

    #[test]
    fn delayed_jump_does_not_suppress_next_think() {
        // Reset records only ACTION_JUMP (be_ea.c:450).
        let mut ea = ElementaryActions::new();
        ea.delayed_jump();
        assert_ne!(ea.input().actionflags & ACTION_DELAYEDJUMP, 0);
        ea.reset_input();
        assert_eq!(ea.input().actionflags, 0);
        ea.jump();
        assert_ne!(ea.input().actionflags & ACTION_JUMP, 0);
    }

    #[test]
    fn move_caps_speed_and_copies_dir_verbatim() {
        // be_ea.c:383-399, MAX_USERMOVE 400 (be_ea.c:41).
        let mut ea = ElementaryActions::new();
        ea.move_([2.0, 0.0, 0.0], 800.0); // rocket-jump travel asks 800
        assert_eq!(ea.input().dir, [2.0, 0.0, 0.0]); // not normalized
        assert_eq!(ea.input().speed, 400.0);
        ea.move_([0.0, 1.0, 0.0], -500.0);
        assert_eq!(ea.input().speed, -400.0);
        ea.move_([0.0, 0.0, 1.0], 123.5);
        assert_eq!(ea.input().dir, [0.0, 0.0, 1.0]);
        assert_eq!(ea.input().speed, 123.5);
    }

    #[test]
    fn view_and_weapon_last_call_wins() {
        // be_ea.c:145-157,401-413
        let mut ea = ElementaryActions::new();
        ea.view([10.0, 20.0, 0.0]);
        ea.view([90.0, -45.0, 0.0]);
        assert_eq!(ea.input().viewangles, [90.0, -45.0, 0.0]);
        ea.select_weapon(5);
        ea.select_weapon(9);
        assert_eq!(ea.input().weapon, 9);
    }

    #[test]
    fn get_input_stamps_thinktime_without_resetting() {
        // be_ea.c:424-436
        let mut ea = ElementaryActions::new();
        ea.attack();
        ea.move_([1.0, 0.0, 0.0], 400.0);
        let input = ea.get_input(0.05);
        assert_eq!(input.thinktime, 0.05);
        assert_eq!(input.actionflags, ACTION_ATTACK);
        assert_eq!(input.speed, 400.0);
        // Accumulator retains everything, thinktime included.
        assert_eq!(ea.input(), input);
    }

    #[test]
    fn reset_clears_but_keeps_view_and_weapon() {
        // be_ea.c:438-456: viewangles/weapon survive reset.
        let mut ea = ElementaryActions::new();
        ea.view([30.0, 60.0, 0.0]);
        ea.select_weapon(5);
        ea.move_([1.0, 0.0, 0.0], 400.0);
        ea.attack();
        let _ = ea.get_input(0.1);
        ea.reset_input();
        let input = ea.input();
        assert_eq!(input.thinktime, 0.0);
        assert_eq!(input.dir, [0.0; 3]);
        assert_eq!(input.speed, 0.0);
        assert_eq!(input.actionflags, 0);
        assert_eq!(input.viewangles, [30.0, 60.0, 0.0]);
        assert_eq!(input.weapon, 5);
    }

    #[test]
    fn end_regular_is_noop() {
        // be_ea.c:415-418: empty body.
        let mut ea = ElementaryActions::new();
        ea.attack();
        let before = ea.input();
        ea.end_regular(0.1);
        assert_eq!(ea.input(), before);
    }

    #[test]
    fn client_command_strings_exact() {
        // be_ea.c:51-143 va() formats, byte for byte.
        let ea = ElementaryActions::new();
        assert_eq!(ea.say("hello").0, "say hello");
        assert_eq!(ea.say_team("go go").0, "say_team go go");
        assert_eq!(ea.tell(3, "psst").0, "tell 3, psst"); // comma quirk
        assert_eq!(ea.use_item("item_quad").0, "use item_quad");
        assert_eq!(
            ea.drop_item("weapon_rocketlauncher").0,
            "drop weapon_rocketlauncher"
        );
        assert_eq!(ea.use_inv("medkit").0, "invuse medkit");
        assert_eq!(ea.drop_inv("medkit").0, "invdrop medkit");
        assert_eq!(ea.command("grappleon").0, "grappleon");
        // Commands do not touch the accumulator.
        assert_eq!(ea.input(), BotInput::default());
    }
}
