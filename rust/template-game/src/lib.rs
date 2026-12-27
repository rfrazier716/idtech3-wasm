//! Template SDK game module: copy this crate to start a
//! game.
//!
//! This is the smallest honest game module at the typed
//! boundary, the SDK form of `guest/template`. It answers
//! the game calls, prints through the host trait, keeps
//! its state in a value the engine owns (no state cell, no
//! globals), seeds its RNG from the init call (the only
//! entropy a deterministic game may use), and declares its
//! map entities in `entities.json` beside this crate so
//! map editors know the classnames instead of flagging
//! them unknown. The classname constants below mirror that
//! manifest; the tests in this crate assert they agree.
//!
//! What a real game adds next: a `NativeWorld` split from
//! private state, spawning from the entity token stream,
//! client connect and think, and movement from the shared
//! movement crate. `pushcube-game` is that finished shape
//! at small scale; this template is where you start
//! reading. Registration is one constructor function
//! pointer in the app `ModuleSpec`; there is no module
//! file to package, only asset pk3s beside the binary.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;

use game_api::{
    GameAnswer, GameCall, GameHost, GameModule, ModuleFault, NativeWorld, WorldEntities,
};

/// Classnames this module implements. Mirror of
/// entities.json; keep the two in agreement (the test
/// below enforces it).
pub const ENTITY_CLASSNAMES: &[&str] = &["func_template_mover", "info_template_spawn"];

/// The deterministic RNG the guest runtime carried,
/// inlined because an SDK game crate has no runtime cell
/// to borrow one from. Xorshift32; seed zero maps to a
/// fixed nonzero state, as the guest form did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: i32) -> Self {
        let s = seed as u32;
        Rng(if s == 0 { 0x9E37_79B9 } else { s })
    }

    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// Uniform in [0, n). n must be positive.
    pub fn below(&mut self, n: u32) -> u32 {
        self.next_u32() % n
    }

    /// Uniform in [0, 1) with 24 bits of precision.
    pub fn unit_f32(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 * (1.0 / 16_777_216.0)
    }

    /// Uniform in [lo, hi).
    pub fn range_f32(&mut self, lo: f32, hi: f32) -> f32 {
        lo + self.unit_f32() * (hi - lo)
    }
}

pub struct TemplateGame {
    world: NativeWorld,
    rng: Rng,
    level_time: i32,
    frames: i32,
}

impl Default for TemplateGame {
    fn default() -> Self {
        Self::new()
    }
}

impl TemplateGame {
    pub fn new() -> Self {
        Self {
            world: NativeWorld::default(),
            rng: Rng::new(0),
            level_time: 0,
            frames: 0,
        }
    }

    pub fn frames(&self) -> i32 {
        self.frames
    }

    pub fn level_time(&self) -> i32 {
        self.level_time
    }
}

/// Constructor for an app `ModuleSpec` game slot.
pub fn module() -> Box<dyn GameModule> {
    Box::new(TemplateGame::new())
}

impl GameModule for TemplateGame {
    fn dispatch(
        &mut self,
        host: &mut dyn GameHost,
        call: GameCall,
    ) -> Result<GameAnswer, ModuleFault> {
        match call {
            GameCall::Init {
                level_time_ms,
                random_seed,
                ..
            } => {
                // The seed is the game's only entropy
                // source; same seed and same calls must
                // give the same transcript.
                self.level_time = level_time_ms;
                self.rng = Rng::new(random_seed);
                self.frames = 0;
                host.print("template: game initialized\n");
                Ok(GameAnswer::Done)
            }
            GameCall::Shutdown { .. } => {
                host.print("template: shutdown\n");
                Ok(GameAnswer::Done)
            }
            GameCall::RunFrame { level_time_ms } => {
                self.level_time = level_time_ms;
                self.frames += 1;
                Ok(GameAnswer::Done)
            }
            GameCall::ClientConnect { .. } => Ok(GameAnswer::ClientConnect {
                allow: true,
                deny_reason: String::new(),
            }),
            GameCall::ConsoleCommand => Ok(GameAnswer::ConsoleCommand { handled: false }),
            // Client lifecycle is accepted and ignored
            // until the game grows rules for it.
            GameCall::ClientBegin { .. }
            | GameCall::ClientUserInfoChanged { .. }
            | GameCall::ClientDisconnect { .. }
            | GameCall::ClientCommand { .. }
            | GameCall::ClientThink { .. }
            | GameCall::BotAiStartFrame { .. } => Ok(GameAnswer::Done),
        }
    }

    fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
        f(&mut self.world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_classnames_agree() {
        let manifest = include_str!("../entities.json");
        for classname in ENTITY_CLASSNAMES {
            assert!(
                manifest.contains(classname),
                "entities.json is missing {classname}"
            );
        }
        assert_eq!(
            manifest.matches("\"classname\"").count(),
            ENTITY_CLASSNAMES.len()
        );
    }

    #[test]
    fn rng_is_deterministic_per_seed() {
        let mut a = Rng::new(42);
        let mut b = Rng::new(42);
        for _ in 0..16 {
            assert_eq!(a.next_u32(), b.next_u32());
        }
        let mut zero = Rng::new(0);
        assert_ne!(zero.next_u32(), 0);
    }
}
