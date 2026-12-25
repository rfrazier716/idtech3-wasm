//! Bot library exact layer (M2): the deterministic half of botlib.
//!
//! AAS world parsing and queries, routing travel times, movement
//! prediction, elementary actions, character interpolation, fuzzy
//! weights, and weapon choice. Every function here is exact-testable
//! against the C implementation; the statistical decision layer
//! (goals, movement execution, chat) is M3 and builds on this.
//!
//! Precompiled `.aas` reachability is trusted as data (Ryan,
//! 2026-12-25). Forced reachability/cluster derivation
//! (`be_aas_reach.c`, `be_aas_cluster.c` recompute paths) is a named
//! divergence, not ported in M2.
//!
//! Coupling inventory (named contract, preserved faithfully): travel
//! types/flags in `.aas`, Q3 movement constants as `phys_*` libvars,
//! `rs_*` travel costs, rocket-jump splash reimplementation, Q3
//! item/weapon indices, gametype/grapple libvars. See
//! `docs/botlib-m2-exact-layer.md`.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod aas;
pub mod character;
pub mod chat;
pub mod config;
pub mod dispatch;
pub mod ea;
pub mod genetic;
pub mod goal;
pub mod instance;
pub mod move_ai;
pub mod movement;
pub mod rng;
pub mod route;
pub mod weapon;
pub mod weight;

/// 3D vector, C `vec3_t`.
pub type Vec3 = [f32; 3];
