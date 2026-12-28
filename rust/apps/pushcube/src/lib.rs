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
//! Composition drives the registered modules through
//! the product frame loop: each slot is constructed
//! fresh at its load point and called through the typed
//! host face of the engine dispatch. The parity tests in
//! this crate also drive the modules directly against
//! recording hosts.
// std on native targets so the cdylib links there;
// the wasm entry build is no_std over the web host
// allocator and panic handler.
#![cfg_attr(target_arch = "wasm32", no_std)]
// Deny, not forbid: the wasm entry export below is the
// one unsafe surface (no_mangle), allowed at its site.
#![deny(unsafe_code)]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;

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

/// Composition configured for push-cube: the native
/// registration plus its asset packs. Push-cube is a mod
/// over the OpenArena assets (player models, shaders,
/// charset, crosshair), so the pack list is the baseoa
/// set with the asset-only `pushcube/pak0.pk3` overlay
/// (the map, no module code) fetched after it and
/// mounted over it.
pub fn composition_config() -> CompositionConfig {
    let mut packs: Vec<String> = engine::BASEOA_PAKS
        .iter()
        .map(|pak| String::from(*pak))
        .collect();
    packs.push(String::from("pushcube/pak0.pk3"));
    CompositionConfig {
        assets: AssetConfig {
            fs_game: String::from("pushcube"),
            packs,
        },
        modules: Some(module_spec()),
    }
}

/// Wasm entry: this app crate is the composition root
/// the browser shell instantiates. It provides
/// `idt3_create` over its registered native modules;
/// every other export is the web host's surface, linked
/// in beside it.
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn idt3_create() -> *mut host_web::wasm::HostState {
    host_web::wasm::create_with_config(composition_config())
}
