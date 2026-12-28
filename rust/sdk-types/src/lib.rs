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

/// What a trace hit: the sweep answer game and cgame share.
/// Field meanings are the stock `trace_t` and `cplane_t` ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    /// Fraction of the sweep completed, 0 to 1.
    pub fraction: f32,
    pub end: Vec3,
    /// The surface hit, when the sweep hit one.
    pub plane_normal: Vec3,
    pub plane_dist: f32,
    /// Plane axis class (`cplane_t.type`: 0..2 axial, 3 non-axial,
    /// 4..5 negative box planes from `CM_TempBoxModel`).
    pub plane_type: u8,
    /// Normal sign bitmask (`cplane_t.signbits`: x + 2*y + 4*z).
    pub plane_signbits: u8,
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
            plane_type: 0,
            plane_signbits: 0,
            surface_flags: 0,
            contents: 0,
            entity: EntityNum::NONE.get() as i32,
            all_solid: false,
            start_solid: false,
        }
    }
}

/// A cvar's readings, as registration and update traps
/// answered them. `modification_count` increments on each
/// change so modules and the QVM adapter can detect updates.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CvarValue {
    pub modification_count: i32,
    pub value: f32,
    pub integer: i32,
    pub string: String,
}

/// How a console command sent by a module is scheduled
/// (`cbufExec_t`, `q_shared.h`). The engine may still
/// rewrite immediate restart and quit commands to queued
/// ones; that rewrite is observable stock behavior, not a
/// module choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecMode {
    Now,
    Insert,
    Append,
}

/// Wall-clock reading returned by `*_REAL_TIME`: epoch
/// seconds plus broken-down calendar fields matching stock
/// `qtime_t`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RealTime {
    pub seconds: i32,
    pub tm_sec: i32,
    pub tm_min: i32,
    pub tm_hour: i32,
    pub tm_mday: i32,
    pub tm_mon: i32,
    pub tm_year: i32,
    pub tm_wday: i32,
    pub tm_yday: i32,
    pub tm_isdst: i32,
}

impl RealTime {
    /// The nine `qtime_t` words in stock struct order.
    pub const fn fields(&self) -> [i32; 9] {
        [
            self.tm_sec,
            self.tm_min,
            self.tm_hour,
            self.tm_mday,
            self.tm_mon,
            self.tm_year,
            self.tm_wday,
            self.tm_yday,
            self.tm_isdst,
        ]
    }
}

/// Stock `refEntityType_t` values (`tr_types.h`).
pub mod ref_entity_type {
    pub const MODEL: i32 = 0;
    pub const POLY: i32 = 1;
    pub const SPRITE: i32 = 2;
    pub const BEAM: i32 = 3;
    pub const RAIL_CORE: i32 = 4;
    pub const RAIL_RINGS: i32 = 5;
    pub const LIGHTNING: i32 = 6;
    pub const PORTALSURFACE: i32 = 7;
}

/// Stock `RF_*` render effect flags (`tr_types.h`).
pub mod render_fx {
    pub const MINLIGHT: i32 = 0x0001;
    pub const THIRD_PERSON: i32 = 0x0002;
    pub const FIRST_PERSON: i32 = 0x0004;
    pub const DEPTHHACK: i32 = 0x0008;
    pub const CROSSHAIR: i32 = 0x0010;
    pub const NOSHADOW: i32 = 0x0040;
    pub const LIGHTING_ORIGIN: i32 = 0x0080;
    pub const SHADOW_PLANE: i32 = 0x0100;
    pub const WRAP_FRAMES: i32 = 0x0200;
}

/// Stock `RDF_*` scene flags (`tr_types.h`).
pub mod scene_flags {
    /// Draw scene without a loaded world model (for 3D UI views).
    pub const NOWORLDMODEL: i32 = 0x0001;
    /// Teleportation hyperspace effect.
    pub const HYPERSPACE: i32 = 0x0004;
}

/// One entity submitted to the scene for this frame, carrying
/// every field of stock `refEntity_t` (`tr_types.h`). Shared
/// by cgame and UI, so it lives here rather than in either
/// module API.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefEntity {
    pub re_type: i32,
    pub renderfx: i32,
    pub model: ModelHandle,
    pub lighting_origin: Vec3,
    pub shadow_plane: f32,
    pub axis: [Vec3; 3],
    pub non_normalized_axes: bool,
    pub origin: Vec3,
    pub frame: i32,
    pub old_origin: Vec3,
    pub old_frame: i32,
    pub backlerp: f32,
    pub skin_num: i32,
    pub skin: SkinHandle,
    pub custom_shader: ShaderHandle,
    pub shader_rgba: [u8; 4],
    pub shader_tex_coord: [f32; 2],
    pub shader_time: f32,
    pub radius: f32,
    pub rotation: f32,
}

impl Default for RefEntity {
    fn default() -> Self {
        Self {
            re_type: ref_entity_type::MODEL,
            renderfx: 0,
            model: ModelHandle::default(),
            lighting_origin: [0.0; 3],
            shadow_plane: 0.0,
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            non_normalized_axes: false,
            origin: [0.0; 3],
            frame: 0,
            old_origin: [0.0; 3],
            old_frame: 0,
            backlerp: 0.0,
            skin_num: 0,
            skin: SkinHandle::default(),
            custom_shader: ShaderHandle::default(),
            shader_rgba: [255; 4],
            shader_tex_coord: [0.0; 2],
            shader_time: 0.0,
            radius: 0.0,
            rotation: 0.0,
        }
    }
}

/// One scene submission's view, carrying every field of stock
/// `refdef_t` (`tr_types.h`): viewport rectangle, field of
/// view, camera pose, shader clock, scene flags, area
/// visibility mask, and deform-text strings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneView {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub fov: [f32; 2],
    pub origin: Vec3,
    pub axis: [Vec3; 3],
    pub time_ms: i32,
    pub rdflags: i32,
    pub areamask: [u8; 32],
    pub text: [[u8; 32]; 8],
}

impl Default for SceneView {
    fn default() -> Self {
        Self {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            fov: [90.0, 90.0],
            origin: [0.0; 3],
            axis: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            time_ms: 0,
            rdflags: 0,
            areamask: [0; 32],
            text: [[0; 32]; 8],
        }
    }
}

/// Renderer configuration exposed to cgame and UI, carrying
/// every field of stock `glconfig_t` (`tr_types.h`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlConfig {
    pub renderer_string: String,
    pub vendor_string: String,
    pub version_string: String,
    pub extensions_string: String,
    pub max_texture_size: i32,
    pub num_texture_units: i32,
    pub color_bits: i32,
    pub depth_bits: i32,
    pub stencil_bits: i32,
    pub driver_type: i32,
    pub hardware_type: i32,
    pub device_supports_gamma: bool,
    pub texture_compression: i32,
    pub texture_env_add_available: bool,
    pub vid_width: i32,
    pub vid_height: i32,
    pub window_aspect: f32,
    pub display_frequency: i32,
    pub is_fullscreen: bool,
    pub stereo_enabled: bool,
    pub smp_active: bool,
}

/// Number of glyph entries in a stock `fontInfo_t`.
pub const GLYPHS_PER_FONT: usize = 256;

/// One glyph's metrics and atlas coordinates (`glyphInfo_t`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInfo {
    pub height: i32,
    pub top: i32,
    pub bottom: i32,
    pub pitch: i32,
    pub x_skip: i32,
    pub image_width: i32,
    pub image_height: i32,
    pub s: f32,
    pub t: f32,
    pub s2: f32,
    pub t2: f32,
    pub glyph: ShaderHandle,
    pub shader_name: [u8; 32],
}

impl Default for GlyphInfo {
    fn default() -> Self {
        Self {
            height: 0,
            top: 0,
            bottom: 0,
            pitch: 0,
            x_skip: 0,
            image_width: 0,
            image_height: 0,
            s: 0.0,
            t: 0.0,
            s2: 0.0,
            t2: 0.0,
            glyph: ShaderHandle::default(),
            shader_name: [0; 32],
        }
    }
}

/// Registered font metrics (`fontInfo_t`). Returned boxed
/// across host calls because 256 glyphs weigh ~20 KB.
#[derive(Clone, Debug, PartialEq)]
pub struct FontInfo {
    pub glyphs: [GlyphInfo; GLYPHS_PER_FONT],
    pub glyph_scale: f32,
    pub name: [u8; 64],
}

impl Default for FontInfo {
    fn default() -> Self {
        Self {
            glyphs: [GlyphInfo::default(); GLYPHS_PER_FONT],
            glyph_scale: 0.0,
            name: [0; 64],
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
        assert_eq!(trace.plane_type, 0);
        assert_eq!(trace.plane_signbits, 0);
    }

    #[test]
    fn lossless_contract_structs_carry_full_legacy_fields() {
        let cvar = CvarValue {
            modification_count: 7,
            value: 1.5,
            integer: 1,
            string: String::from("1.5"),
        };
        assert_eq!(cvar.modification_count, 7);

        let rt = RealTime {
            seconds: 1_700_000_000,
            tm_sec: 1,
            tm_min: 2,
            tm_hour: 3,
            tm_mday: 4,
            tm_mon: 5,
            tm_year: 126,
            tm_wday: 6,
            tm_yday: 150,
            tm_isdst: 0,
        };
        assert_eq!(rt.fields(), [1, 2, 3, 4, 5, 126, 6, 150, 0]);

        let ent = RefEntity {
            re_type: ref_entity_type::RAIL_CORE,
            renderfx: render_fx::DEPTHHACK | render_fx::LIGHTING_ORIGIN,
            lighting_origin: [1.0, 2.0, 3.0],
            shadow_plane: 12.5,
            skin_num: 3,
            shader_tex_coord: [0.25, 0.75],
            ..RefEntity::default()
        };
        assert_eq!(ent.re_type, ref_entity_type::RAIL_CORE);
        assert_eq!(ent.renderfx, 0x0088);
        assert_eq!(ent.lighting_origin, [1.0, 2.0, 3.0]);
        assert_eq!(ent.shadow_plane, 12.5);
        assert_eq!(ent.skin_num, 3);
        assert_eq!(ent.shader_tex_coord, [0.25, 0.75]);
        assert_eq!(ent.shader_rgba, [255; 4]);

        let mut text = [[0u8; 32]; 8];
        text[0][..2].copy_from_slice(b"OK");
        let view = SceneView {
            x: 10,
            y: 20,
            width: 640,
            height: 480,
            rdflags: scene_flags::NOWORLDMODEL,
            text,
            ..SceneView::default()
        };
        assert_eq!(
            (view.x, view.y, view.width, view.height),
            (10, 20, 640, 480)
        );
        assert_eq!(view.rdflags, 1);
        assert_eq!(&view.text[0][..2], b"OK");

        let gl = GlConfig {
            renderer_string: String::from("WebGL2"),
            vendor_string: String::from("Test"),
            version_string: String::from("2.0"),
            extensions_string: String::from("EXT"),
            max_texture_size: 8192,
            num_texture_units: 8,
            color_bits: 32,
            depth_bits: 24,
            stencil_bits: 8,
            driver_type: 0,
            hardware_type: 0,
            device_supports_gamma: true,
            texture_compression: 1,
            texture_env_add_available: true,
            vid_width: 1280,
            vid_height: 720,
            window_aspect: 1280.0 / 720.0,
            display_frequency: 60,
            is_fullscreen: true,
            stereo_enabled: false,
            smp_active: false,
        };
        assert_eq!(gl.max_texture_size, 8192);
        assert_eq!(gl.display_frequency, 60);
        assert!(gl.is_fullscreen);

        let mut font = FontInfo {
            glyph_scale: 0.5,
            ..FontInfo::default()
        };
        font.glyphs[b'A' as usize] = GlyphInfo {
            height: 24,
            x_skip: 16,
            s: 0.1,
            t: 0.2,
            s2: 0.3,
            t2: 0.4,
            glyph: ShaderHandle::from_raw(9),
            ..GlyphInfo::default()
        };
        assert_eq!(font.glyphs.len(), GLYPHS_PER_FONT);
        assert_eq!(font.glyphs[b'A' as usize].glyph.raw(), 9);
    }
}
