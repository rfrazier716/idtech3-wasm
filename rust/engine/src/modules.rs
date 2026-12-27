//! Type-erased module registration: the `ModuleSpec` an
//! app hands composition, with each slot independently a
//! native module or a QVM adapter.
//!
//! Erasure is the build-time contract: composition names
//! `Box<dyn GameModule>` and siblings, never a concrete
//! game type, so editing a game crate recompiles that
//! crate and relinks, not the engine. Constructors are
//! non-capturing function pointers, so game, cgame, and
//! UI cannot smuggle shared references to each other
//! through registration.

use alloc::boxed::Box;

use cgame_api::CgameModule;
use game_api::GameModule;
use sdk_types::ModuleSpec;
use ui_api::UiModule;

/// The concrete registration shape composition accepts.
pub type SdkModuleSpec = ModuleSpec<dyn GameModule, dyn CgameModule, dyn UiModule>;

/// One fresh set of type-erased modules, as constructed
/// from a spec at map load or menu restart.
pub struct ModuleSet {
    pub game: Box<dyn GameModule>,
    pub cgame: Box<dyn CgameModule>,
    pub ui: Box<dyn UiModule>,
}

/// All three slots legacy QVM, the OpenArena shape.
pub fn qvm_module_spec() -> SdkModuleSpec {
    SdkModuleSpec::new(
        runtime::sdk_adapter::qvm_game_module,
        runtime::sdk_adapter::qvm_cgame_module,
        runtime::sdk_adapter::qvm_ui_module,
    )
}

/// The legacy QVM game constructor, for mixed-slot specs:
/// native cgame and UI beside a QVM game, or the reverse.
/// Each constructor is a non-capturing function pointer,
/// same registration shape as a native module.
pub fn qvm_game_module() -> Box<dyn GameModule> {
    runtime::sdk_adapter::qvm_game_module()
}

/// The legacy QVM cgame constructor, for mixed-slot specs.
pub fn qvm_cgame_module() -> Box<dyn CgameModule> {
    runtime::sdk_adapter::qvm_cgame_module()
}

/// The legacy QVM UI constructor, for mixed-slot specs.
pub fn qvm_ui_module() -> Box<dyn UiModule> {
    runtime::sdk_adapter::qvm_ui_module()
}

/// Construct a fresh module set from a spec. Nothing
/// carries over between sets except engine state.
pub fn construct_modules(spec: &SdkModuleSpec) -> ModuleSet {
    let (game, cgame, ui) = spec.construct();
    ModuleSet { game, cgame, ui }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use alloc::vec::Vec;
    use game_api::{GameAnswer, GameCall, GameHost, NativeWorld, WorldEntities};
    use sdk_types::ModuleFault;

    /// A native game module beside QVM cgame and UI: the
    /// mixed-slot shape, constructed through the spec.
    struct NativeGame {
        world: NativeWorld,
        frames: i32,
    }

    impl GameModule for NativeGame {
        fn dispatch(
            &mut self,
            _host: &mut dyn GameHost,
            call: GameCall,
        ) -> Result<GameAnswer, ModuleFault> {
            if matches!(call, GameCall::RunFrame { .. }) {
                self.frames += 1;
            }
            Ok(GameAnswer::Done)
        }
        fn with_world_entities(&mut self, f: &mut dyn FnMut(&mut dyn WorldEntities)) {
            f(&mut self.world);
        }
    }

    fn native_game() -> Box<dyn GameModule> {
        Box::new(NativeGame {
            world: NativeWorld::new(2, 1),
            frames: 0,
        })
    }

    #[test]
    fn mixed_slots_construct_through_spec() {
        let spec = SdkModuleSpec::new(
            native_game,
            runtime::sdk_adapter::qvm_cgame_module,
            runtime::sdk_adapter::qvm_ui_module,
        );
        let mut set = construct_modules(&spec);
        let mut world_count = 0;
        set.game
            .with_world_entities(&mut |world| world_count = world.count());
        assert_eq!(world_count, 2);
        // A fresh set shares nothing with the last.
        let mut again = construct_modules(&spec);
        let mut again_count = 0;
        again
            .game
            .with_world_entities(&mut |world| again_count = world.count());
        assert_eq!(again_count, 2);
        let _ = String::new();
        let _: Vec<u8> = Vec::new();
    }

    #[test]
    fn qvm_spec_constructs_all_slots() {
        let spec = qvm_module_spec();
        let mut set = construct_modules(&spec);
        let mut count = usize::MAX;
        set.game
            .with_world_entities(&mut |world| count = world.count());
        assert_eq!(count, 0, "unlocated QVM game lends an empty world");
    }
}
