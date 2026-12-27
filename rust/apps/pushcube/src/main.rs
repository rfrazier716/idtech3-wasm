//! Headless push-cube app binary: construct the module
//! set composition would drive, and report the wiring.
//! This is the artifact the `legacy-qvm` feature size
//! measurement builds with and without the feature; the
//! frame-loop drive itself is issue #102.
#![forbid(unsafe_code)]

fn main() {
    let config = pushcube_app::composition_config();
    println!(
        "pushcube app: fs_game={} packs={:?}",
        config.assets.fs_game, config.assets.packs
    );
    let spec = config.modules.expect("module registration");
    let mut set = engine::modules::construct_modules(&spec);
    let mut world_count = 0;
    set.game
        .with_world_entities(&mut |world| world_count = world.count());
    println!("pushcube app: native modules constructed, world entities {world_count}");

    #[cfg(feature = "legacy-qvm")]
    {
        let legacy = pushcube_app::legacy_module_spec();
        let mut legacy_set = engine::modules::construct_modules(&legacy);
        let mut legacy_count = 0;
        legacy_set
            .game
            .with_world_entities(&mut |world| legacy_count = world.count());
        println!("pushcube app: legacy QVM modules constructed, world entities {legacy_count}");
        let mixed = pushcube_app::mixed_module_spec();
        let _mixed_set = engine::modules::construct_modules(&mixed);
        println!("pushcube app: mixed native/QVM modules constructed");
    }
}
