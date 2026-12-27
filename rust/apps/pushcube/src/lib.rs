//! Push-cube SDK app: wiring only.
//!
//! This is the Tier 3 shape an SDK author ships: register
//! the game, cgame, and UI constructors in a `ModuleSpec`,
//! name the asset-only pk3 overlay, and hand both to
//! engine composition. No game logic lives here, and no
//! engine logic either; the crate exists so the two sides
//! can name each other in exactly one place. Constructors
//! are non-capturing function pointers, so the modules
//! cannot smuggle shared references to each other through
//! registration.
//!
//! Composition holds this registration and constructs
//! module sets from it. Driving the constructed modules
//! through the product frame loop is the remaining
//! cutover (issue #102); until it lands, the parity tests
//! in this crate drive the modules directly against
//! recording hosts.
#![forbid(unsafe_code)]

use engine::modules::SdkModuleSpec;
use engine::{AssetConfig, CompositionConfig};

/// The native push-cube modules in all three slots.
pub fn module_spec() -> SdkModuleSpec {
    SdkModuleSpec::new(
        pushcube_game::module,
        pushcube_cgame::module,
        pushcube_ui::module,
    )
}

/// The template game beside the push-cube cgame and UI:
/// the starting shape for a new SDK game, proving the
/// template registers in the same slot.
pub fn template_module_spec() -> SdkModuleSpec {
    SdkModuleSpec::new(
        template_game::module,
        pushcube_cgame::module,
        pushcube_ui::module,
    )
}

/// All three slots legacy QVM, the OpenArena shape. Behind
/// the `legacy-qvm` feature so a pure SDK build does not
/// name the adapter constructors.
#[cfg(feature = "legacy-qvm")]
pub fn legacy_module_spec() -> SdkModuleSpec {
    engine::modules::qvm_module_spec()
}

/// Mixed slots for differential testing: native game,
/// QVM cgame and UI.
#[cfg(feature = "legacy-qvm")]
pub fn mixed_module_spec() -> SdkModuleSpec {
    SdkModuleSpec::new(
        pushcube_game::module,
        engine::modules::qvm_cgame_module,
        engine::modules::qvm_ui_module,
    )
}

/// Composition configured for push-cube: the asset-only
/// overlay (map and textures in `pushcube/pak0.pk3`, no
/// module code in the pack) plus the native registration.
pub fn composition_config() -> CompositionConfig {
    CompositionConfig {
        assets: AssetConfig::overlay("pushcube", &["pak0.pk3"]),
        modules: Some(module_spec()),
    }
}
