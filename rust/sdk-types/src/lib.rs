//! Shared contract types for single-binary SDK games: what a
//! game, cgame, and UI module and the engine agree on before
//! any of the three module contracts in `game-api`,
//! `cgame-api`, and `ui-api`.
//!
//! The boundary this crate serves is a compile-time contract,
//! not a sandbox. A game author ships engine and game in one
//! binary; crate discipline (the four-tier dependency DAG in
//! `rust/guardrails.toml`) keeps the three modules from naming
//! each other or engine internals, and that is all it does.
//! Untrusted code belongs in a QVM module, which the engine
//! runs behind the same module traits through its adapter.
//!
//! Two rules carry the design:
//!
//! - Errors are values. A module returns
//!   `Result<_, ModuleFault>` where a QVM guest called
//!   `trap_Error`; the engine decides whether that drops the
//!   game or ends the program. An accidental panic in game
//!   code is not a fault value: on `wasm32-unknown-unknown` it
//!   aborts the whole instance. That is the accepted cost of
//!   trusted, linked-in game code, and it is why module code
//!   should return faults instead of unwrapping.
//! - Re-entrancy is cooperative. When a host call must enter
//!   the module again before it can finish (a console command
//!   that runs now, a screen update that refreshes, a drop
//!   that notifies), the host does not call back through a
//!   borrowed module. It returns [`HostStep::Nested`] and the
//!   caller, which owns disjoint borrows of module and host,
//!   drives the nested call and then resumes the host. The
//!   borrow checker, not a runtime cell, is what makes the
//!   nested call sound.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;

pub use abi::{EntityNum, EntityState, PlayerState, UserCmd, Word};

/// A three-component vector in world units.
pub type Vec3 = [f32; 3];

/// Why a module call or host call failed, as a value. The
/// message is console-ready text, as the guest spelled it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModuleFault {
    /// Ends the game in progress and returns to the menu
    /// (`ERR_DROP`). The engine stays alive.
    Drop(String),
    /// Ends the program (`ERR_FATAL`).
    Fatal(String),
}

impl ModuleFault {
    pub fn drop(message: impl Into<String>) -> Self {
        Self::Drop(message.into())
    }

    pub fn fatal(message: impl Into<String>) -> Self {
        Self::Fatal(message.into())
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Drop(message) | Self::Fatal(message) => message,
        }
    }

    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Fatal(_))
    }
}

impl core::fmt::Display for ModuleFault {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.message())
    }
}

/// One step of a host call that may need the module again
/// before it can answer.
///
/// `Done` carries the call's answer. `Nested` carries the
/// module call the host needs performed first; the caller
/// dispatches it against the module with the same host, then
/// calls the host's `resume` with the nested answer, which
/// returns the next step. A host that returns `Nested` owns
/// the continuation state for the suspended call; the nested
/// call value itself is plain data the caller may clone for
/// the resume leg.
///
/// The loop the caller writes is short and always the same
/// shape:
///
/// ```text
/// let mut step = host.update_screen()?;
/// let answer = loop {
///     match step {
///         HostStep::Done(answer) => break answer,
///         HostStep::Nested(call) => {
///             let nested = module.dispatch(host, call.clone())?;
///             step = host.resume(call, nested)?;
///         }
///     }
/// };
/// ```
///
/// Depth is the host's to bound: a host that keeps answering
/// `Nested` past its nesting limit returns a fault instead,
/// the way the C screen update faults on recursion.
#[must_use = "a nested step that is dropped never runs the nested call"]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostStep<T, C> {
    Done(T),
    Nested(C),
}

impl<T, C> HostStep<T, C> {
    pub fn is_done(&self) -> bool {
        matches!(self, Self::Done(_))
    }

    pub fn is_nested(&self) -> bool {
        matches!(self, Self::Nested(_))
    }

    /// Transform the answer of a finished step; a nested step
    /// passes through unchanged.
    pub fn map_done<U>(self, f: impl FnOnce(T) -> U) -> HostStep<U, C> {
        match self {
            Self::Done(answer) => HostStep::Done(f(answer)),
            Self::Nested(call) => HostStep::Nested(call),
        }
    }
}

/// How an app registers its three modules with engine
/// composition: one non-capturing constructor per slot.
///
/// The constructors are plain function pointers, so they
/// cannot capture a channel, a shared cell, or a reference
/// into another module. Combined with the zero-globals rule
/// for game crates, game, cgame, and UI have no way to share
/// state except through the engine: snapshots, configstrings,
/// and commands, which is the discipline prediction and
/// multiplayer already depend on.
///
/// Slots are independent. A test app may register a native
/// game beside QVM cgame and UI adapters, or the reverse;
/// each slot's constructor returns whatever implements that
/// slot's module trait, boxed so the engine composition does
/// not recompile when a game crate changes.
pub struct ModuleSpec<G: ?Sized, C: ?Sized, U: ?Sized> {
    pub game: fn() -> Box<G>,
    pub cgame: fn() -> Box<C>,
    pub ui: fn() -> Box<U>,
}

// Manual impls: the constructors are function pointers,
// cloneable whatever the module trait objects are.
impl<G: ?Sized, C: ?Sized, U: ?Sized> Clone for ModuleSpec<G, C, U> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<G: ?Sized, C: ?Sized, U: ?Sized> Copy for ModuleSpec<G, C, U> {}

impl<G: ?Sized, C: ?Sized, U: ?Sized> ModuleSpec<G, C, U> {
    pub fn new(game: fn() -> Box<G>, cgame: fn() -> Box<C>, ui: fn() -> Box<U>) -> Self {
        Self { game, cgame, ui }
    }

    /// Construct one fresh set of modules, as a map load or a
    /// menu restart does. Nothing carries over between sets
    /// except what the engine itself keeps.
    pub fn construct(&self) -> (Box<G>, Box<C>, Box<U>) {
        ((self.game)(), (self.cgame)(), (self.ui)())
    }
}

/// How deep nested module calls may stack before the driver
/// faults instead of recursing. The C screen update faults on
/// recursion past two; console execution nesting is legitimately
/// deeper. Sixteen bounds the Rust stack a hostile or buggy
/// command chain can spend while staying clear of both.
pub const MAX_NESTED_DEPTH: usize = 16;

/// A client seat on the server, by number. Seats are reused
/// as clients come and go; the reuse is observable and no
/// generation counter hides it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seat(u32);

impl Seat {
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn get(self) -> u32 {
        self.0
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

macro_rules! handle {
    ($name:ident, $what:literal) => {
        #[doc = concat!("A registered ", $what, ", by handle. Handles are append-only within a map and cleared on map change, so a handle never goes stale while the map stands.")]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(i32);

        impl $name {
            pub const fn from_raw(raw: i32) -> Self {
                Self(raw)
            }

            pub const fn raw(self) -> i32 {
                self.0
            }

            /// Zero is the stock no-registration answer.
            pub const fn is_none(self) -> bool {
                self.0 == 0
            }
        }
    };
}

handle!(ModelHandle, "model");
handle!(ShaderHandle, "shader");
handle!(SkinHandle, "skin");
handle!(SoundHandle, "sound");
handle!(FontHandle, "font");

/// What a trace hit: the sweep answer game and cgame share.
/// Field meanings are the stock `trace_t` ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    /// Fraction of the sweep completed, 0 to 1.
    pub fraction: f32,
    pub end: Vec3,
    /// The surface hit, when the sweep hit one.
    pub plane_normal: Vec3,
    pub plane_dist: f32,
    pub surface_flags: i32,
    pub contents: i32,
    /// Entity hit, or the stock none/world numbers.
    pub entity: i32,
    pub all_solid: bool,
    pub start_solid: bool,
}

impl Default for Trace {
    fn default() -> Self {
        Self {
            fraction: 1.0,
            end: [0.0; 3],
            plane_normal: [0.0; 3],
            plane_dist: 0.0,
            surface_flags: 0,
            contents: 0,
            entity: EntityNum::NONE.get() as i32,
            all_solid: false,
            start_solid: false,
        }
    }
}

/// A cvar's three readings, as registration and update traps
/// answered them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CvarValue {
    pub value: f32,
    pub integer: i32,
    pub string: String,
}

/// One entity submitted to the scene for this frame. The
/// fields are the stock `refEntity_t` ones a module sets;
/// renderer-private state is not part of the contract.
/// Shared by cgame and UI, so it lives here rather than in
/// either module API (the APIs never name each other).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefEntity {
    pub model: ModelHandle,
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    pub frame: i32,
    pub old_origin: Vec3,
    pub old_frame: i32,
    pub backlerp: f32,
    pub skin: SkinHandle,
    pub custom_shader: ShaderHandle,
    pub shader_rgba: [u8; 4],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
    pub non_normalized_axes: bool,
}

impl Default for RefEntity {
    fn default() -> Self {
        Self {
            model: ModelHandle::default(),
            origin: [0.0; 3],
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            frame: 0,
            old_origin: [0.0; 3],
            old_frame: 0,
            backlerp: 0.0,
            skin: SkinHandle::default(),
            custom_shader: ShaderHandle::default(),
            shader_rgba: [255; 4],
            shader_time: 0.0,
            radius: 0.0,
            rotation: 0.0,
            non_normalized_axes: false,
        }
    }
}

/// The five cinematic traps as one call. Handles are the
/// stock cinematic numbers; answers are the stock status
/// words, so a module sees the same lifecycle the traps
/// exposed without five near-identical methods.
#[derive(Clone, Debug, PartialEq)]
pub enum Cinematic {
    Play {
        name: String,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        flags: i32,
    },
    Stop {
        handle: i32,
    },
    Run {
        handle: i32,
    },
    Draw {
        handle: i32,
    },
    SetExtents {
        handle: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    },
}

/// One scene submission's view: where the camera stands,
/// which way it faces, and the frame facts the stock
/// `refdef_t` carried beside them. The rectangle is
/// renderer state the host owns from the canvas; time and
/// areamask are module state, so they travel with the call
/// instead of being dropped at the typed boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneView {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    pub fov: [f32; 2],
    pub time_ms: i32,
    pub areamask: [u8; 32],
}

impl Default for SceneView {
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            fov: [90.0, 90.0],
            time_ms: 0,
            areamask: [0; 32],
        }
    }
}

/// Typed field access over the word-array entity state.
///
/// The state itself stays words: that is the snapshot wire
/// shape, and the QVM adapter writes the same words into
/// guest memory. What a native module must not do is
/// sprinkle word indices through game code, so the field
/// layout lives here once, in word order as `entityState_t`
/// lays it out. The netcode field table carries the same
/// indices in wire order; the two are cross-checked by the
/// tests in this crate against the stock offsets.
pub mod entity_state {
    use super::{EntityState, Vec3};
    use abi::Word;

    fn i32_at(state: &EntityState, word: usize) -> i32 {
        state[word].as_i32()
    }
    fn set_i32(state: &mut EntityState, word: usize, value: i32) {
        state[word] = Word::from_i32(value);
    }
    fn vec3_at(state: &EntityState, word: usize) -> Vec3 {
        [
            state[word].as_f32(),
            state[word + 1].as_f32(),
            state[word + 2].as_f32(),
        ]
    }
    fn set_vec3(state: &mut EntityState, word: usize, value: Vec3) {
        for (i, component) in value.iter().enumerate() {
            state[word + i] = Word::from_f32(*component);
        }
    }

    pub fn number(state: &EntityState) -> i32 {
        i32_at(state, 0)
    }
    pub fn set_number(state: &mut EntityState, value: i32) {
        set_i32(state, 0, value)
    }
    pub fn e_type(state: &EntityState) -> i32 {
        i32_at(state, 1)
    }
    pub fn set_e_type(state: &mut EntityState, value: i32) {
        set_i32(state, 1, value)
    }
    pub fn e_flags(state: &EntityState) -> i32 {
        i32_at(state, 2)
    }
    pub fn set_e_flags(state: &mut EntityState, value: i32) {
        set_i32(state, 2, value)
    }

    pub fn pos_tr_type(state: &EntityState) -> i32 {
        i32_at(state, 3)
    }
    pub fn set_pos_tr_type(state: &mut EntityState, value: i32) {
        set_i32(state, 3, value)
    }
    pub fn pos_tr_time(state: &EntityState) -> i32 {
        i32_at(state, 4)
    }
    pub fn set_pos_tr_time(state: &mut EntityState, value: i32) {
        set_i32(state, 4, value)
    }
    pub fn pos_tr_duration(state: &EntityState) -> i32 {
        i32_at(state, 5)
    }
    pub fn set_pos_tr_duration(state: &mut EntityState, value: i32) {
        set_i32(state, 5, value)
    }
    pub fn pos_tr_base(state: &EntityState) -> Vec3 {
        vec3_at(state, 6)
    }
    pub fn set_pos_tr_base(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 6, value)
    }
    pub fn pos_tr_delta(state: &EntityState) -> Vec3 {
        vec3_at(state, 9)
    }
    pub fn set_pos_tr_delta(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 9, value)
    }

    pub fn apos_tr_type(state: &EntityState) -> i32 {
        i32_at(state, 12)
    }
    pub fn set_apos_tr_type(state: &mut EntityState, value: i32) {
        set_i32(state, 12, value)
    }
    pub fn apos_tr_time(state: &EntityState) -> i32 {
        i32_at(state, 13)
    }
    pub fn set_apos_tr_time(state: &mut EntityState, value: i32) {
        set_i32(state, 13, value)
    }
    pub fn apos_tr_duration(state: &EntityState) -> i32 {
        i32_at(state, 14)
    }
    pub fn set_apos_tr_duration(state: &mut EntityState, value: i32) {
        set_i32(state, 14, value)
    }
    pub fn apos_tr_base(state: &EntityState) -> Vec3 {
        vec3_at(state, 15)
    }
    pub fn set_apos_tr_base(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 15, value)
    }
    pub fn apos_tr_delta(state: &EntityState) -> Vec3 {
        vec3_at(state, 18)
    }
    pub fn set_apos_tr_delta(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 18, value)
    }

    pub fn origin(state: &EntityState) -> Vec3 {
        vec3_at(state, 23)
    }
    pub fn set_origin(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 23, value)
    }
    pub fn angles(state: &EntityState) -> Vec3 {
        vec3_at(state, 29)
    }
    pub fn set_angles(state: &mut EntityState, value: Vec3) {
        set_vec3(state, 29, value)
    }
    pub fn ground_entity_num(state: &EntityState) -> i32 {
        i32_at(state, 37)
    }
    pub fn set_ground_entity_num(state: &mut EntityState, value: i32) {
        set_i32(state, 37, value)
    }
    pub fn modelindex(state: &EntityState) -> i32 {
        i32_at(state, 40)
    }
    pub fn set_modelindex(state: &mut EntityState, value: i32) {
        set_i32(state, 40, value)
    }
    pub fn client_num(state: &EntityState) -> i32 {
        i32_at(state, 42)
    }
    pub fn set_client_num(state: &mut EntityState, value: i32) {
        set_i32(state, 42, value)
    }
    pub fn solid(state: &EntityState) -> i32 {
        i32_at(state, 44)
    }
    pub fn set_solid(state: &mut EntityState, value: i32) {
        set_i32(state, 44, value)
    }
    pub fn weapon(state: &EntityState) -> i32 {
        i32_at(state, 48)
    }
    pub fn set_weapon(state: &mut EntityState, value: i32) {
        set_i32(state, 48, value)
    }
}

/// Typed field access over the word-array player state, in
/// `playerState_t` word order. Same rule as
/// [`entity_state`]: the layout lives here once, game code
/// names fields.
pub mod player_state {
    use super::{PlayerState, Vec3};
    use abi::Word;

    fn i32_at(state: &PlayerState, word: usize) -> i32 {
        state[word].as_i32()
    }
    fn set_i32(state: &mut PlayerState, word: usize, value: i32) {
        state[word] = Word::from_i32(value);
    }
    fn vec3_at(state: &PlayerState, word: usize) -> Vec3 {
        [
            state[word].as_f32(),
            state[word + 1].as_f32(),
            state[word + 2].as_f32(),
        ]
    }
    fn set_vec3(state: &mut PlayerState, word: usize, value: Vec3) {
        for (i, component) in value.iter().enumerate() {
            state[word + i] = Word::from_f32(*component);
        }
    }

    pub fn command_time(state: &PlayerState) -> i32 {
        i32_at(state, 0)
    }
    pub fn set_command_time(state: &mut PlayerState, value: i32) {
        set_i32(state, 0, value)
    }
    pub fn pm_type(state: &PlayerState) -> i32 {
        i32_at(state, 1)
    }
    pub fn set_pm_type(state: &mut PlayerState, value: i32) {
        set_i32(state, 1, value)
    }
    pub fn origin(state: &PlayerState) -> Vec3 {
        vec3_at(state, 5)
    }
    pub fn set_origin(state: &mut PlayerState, value: Vec3) {
        set_vec3(state, 5, value)
    }
    pub fn velocity(state: &PlayerState) -> Vec3 {
        vec3_at(state, 8)
    }
    pub fn set_velocity(state: &mut PlayerState, value: Vec3) {
        set_vec3(state, 8, value)
    }
    pub fn gravity(state: &PlayerState) -> i32 {
        i32_at(state, 12)
    }
    pub fn set_gravity(state: &mut PlayerState, value: i32) {
        set_i32(state, 12, value)
    }
    pub fn speed(state: &PlayerState) -> i32 {
        i32_at(state, 13)
    }
    pub fn set_speed(state: &mut PlayerState, value: i32) {
        set_i32(state, 13, value)
    }
    pub fn delta_angles(state: &PlayerState) -> [i32; 3] {
        [i32_at(state, 14), i32_at(state, 15), i32_at(state, 16)]
    }
    pub fn set_delta_angles(state: &mut PlayerState, value: [i32; 3]) {
        for (i, component) in value.iter().enumerate() {
            set_i32(state, 14 + i, *component);
        }
    }
    pub fn ground_entity_num(state: &PlayerState) -> i32 {
        i32_at(state, 17)
    }
    pub fn set_ground_entity_num(state: &mut PlayerState, value: i32) {
        set_i32(state, 17, value)
    }
    pub fn client_num(state: &PlayerState) -> i32 {
        i32_at(state, 35)
    }
    pub fn set_client_num(state: &mut PlayerState, value: i32) {
        set_i32(state, 35, value)
    }
    pub fn weapon(state: &PlayerState) -> i32 {
        i32_at(state, 36)
    }
    pub fn set_weapon(state: &mut PlayerState, value: i32) {
        set_i32(state, 36, value)
    }
    pub fn viewangles(state: &PlayerState) -> Vec3 {
        vec3_at(state, 38)
    }
    pub fn set_viewangles(state: &mut PlayerState, value: Vec3) {
        set_vec3(state, 38, value)
    }
    pub fn viewheight(state: &PlayerState) -> i32 {
        i32_at(state, 41)
    }
    pub fn set_viewheight(state: &mut PlayerState, value: i32) {
        set_i32(state, 41, value)
    }
    /// Stats are game-defined slots; out-of-range reads zero
    /// and writes drop, as at the edge of guest memory.
    pub fn stat(state: &PlayerState, index: usize) -> i32 {
        if index < 16 {
            i32_at(state, 46 + index)
        } else {
            0
        }
    }
    pub fn set_stat(state: &mut PlayerState, index: usize, value: i32) {
        if index < 16 {
            set_i32(state, 46 + index, value);
        }
    }
}

/// A legacy trap the QVM adapter could not decode into a
/// typed host method: botlib, the script tokenizer, the
/// retail UI protocols. Only the adapter produces these and
/// only a legacy sub-trait consumes them; native module
/// code never sees one. Argument words are the raw trap
/// frame past the number, pointers are guest offsets, and
/// the guest slice is the adapter's masked memory, so the
/// legacy execution leg reads and writes exactly where the
/// stock dispatch did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LegacyTrap {
    pub number: i32,
    pub args: [i32; 15],
}

impl LegacyTrap {
    pub fn new(number: i32, args: &[i32]) -> Self {
        let mut words = [0; 15];
        let n = args.len().min(15);
        words[..n].copy_from_slice(&args[..n]);
        Self {
            number,
            args: words,
        }
    }

    /// Argument `n` as the C switch names it: `arg(1)` is
    /// the first word past the trap number.
    pub fn arg(&self, n: usize) -> i32 {
        if n == 0 {
            self.number
        } else {
            self.args.get(n - 1).copied().unwrap_or(0)
        }
    }
}

/// The step a legacy trap settles with: answered with the
/// stock return word, or suspended until a nested module
/// call completes, as botlib user commands and client
/// command captures require.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyStep<C> {
    Answer(i32),
    Nested(C),
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn fault_kinds_and_messages() {
        let drop = ModuleFault::drop("bad map");
        assert!(!drop.is_fatal());
        assert_eq!(drop.message(), "bad map");
        assert_eq!(drop.to_string(), "bad map");
        assert!(ModuleFault::fatal("no renderer").is_fatal());
    }

    #[test]
    fn host_step_shapes() {
        let done: HostStep<i32, u8> = HostStep::Done(3);
        assert!(done.is_done());
        assert_eq!(done.map_done(|v| v + 1), HostStep::Done(4));
        let nested: HostStep<i32, u8> = HostStep::Nested(9);
        assert!(nested.is_nested());
        assert_eq!(nested.map_done(|v| v + 1), HostStep::Nested(9));
    }

    #[test]
    fn module_spec_constructs_fresh_modules() {
        struct Counter(u32);
        fn make() -> Box<Counter> {
            Box::new(Counter(0))
        }
        let spec = ModuleSpec::new(make, make, make);
        let (mut game, cgame, ui) = spec.construct();
        game.0 += 1;
        assert_eq!(game.0, 1);
        assert_eq!(cgame.0, 0);
        assert_eq!(ui.0, 0);
        let (game, _, _) = spec.construct();
        assert_eq!(game.0, 0, "a fresh set shares nothing with the last");
    }

    #[test]
    fn handles_and_trace_defaults() {
        assert!(ShaderHandle::default().is_none());
        assert_eq!(ModelHandle::from_raw(7).raw(), 7);
        let trace = Trace::default();
        assert_eq!(trace.fraction, 1.0);
        assert_eq!(trace.entity, 1023);
    }
    #[test]
    fn state_field_accessors_hit_stock_words() {
        let mut entity: EntityState = [Word::default(); 52];
        entity_state::set_number(&mut entity, 64);
        entity_state::set_e_type(&mut entity, 4);
        entity_state::set_origin(&mut entity, [1.0, 2.0, 3.0]);
        entity_state::set_modelindex(&mut entity, 1);
        entity_state::set_solid(&mut entity, 0x00ff_ffff);
        assert_eq!(entity[0].as_i32(), 64);
        assert_eq!(entity[1].as_i32(), 4);
        assert_eq!(entity[23].as_f32(), 1.0);
        assert_eq!(entity[25].as_f32(), 3.0);
        assert_eq!(entity[40].as_i32(), 1);
        assert_eq!(entity[44].as_i32(), 0x00ff_ffff);
        assert_eq!(entity_state::origin(&entity), [1.0, 2.0, 3.0]);

        let mut player: PlayerState = [Word::default(); 117];
        player_state::set_command_time(&mut player, 1000);
        player_state::set_origin(&mut player, [-160.0, 0.0, 24.0]);
        player_state::set_velocity(&mut player, [160.0, 0.0, 0.0]);
        player_state::set_viewangles(&mut player, [0.0, 45.0, 0.0]);
        player_state::set_viewheight(&mut player, 26);
        player_state::set_stat(&mut player, 0, 100);
        assert_eq!(player[0].as_i32(), 1000);
        assert_eq!(player[5].as_f32(), -160.0);
        assert_eq!(player[8].as_f32(), 160.0);
        assert_eq!(player[39].as_f32(), 45.0);
        assert_eq!(player[41].as_i32(), 26);
        assert_eq!(player[46].as_i32(), 100);
        assert_eq!(player_state::stat(&player, 99), 0);
    }
}
