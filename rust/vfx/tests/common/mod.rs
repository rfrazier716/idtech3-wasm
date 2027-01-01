//! Shared test fixtures: a fake `Scene` that records every call, a
//! plane-world point trace, and a seeded generator for property cases.
//!
//! Oracles live beside the tests that use them and are transcribed
//! from the C each names (C is the spec), in f32 where the C ran as
//! QVM code (q3lcc's `double` is 4 bytes), never from the crate docs.
#![allow(dead_code)]

use contracts::{GameFault, Plane, PointLight, SceneEntity, SceneView};
use vfx::{Scene, SceneVertex, ShaderHandle, TraceResult, Vec3};

/// One recorded `Scene` call.
#[derive(Clone, Debug, PartialEq)]
pub enum SceneCall {
    Clear,
    Entity(SceneEntity),
    Poly {
        shader: ShaderHandle,
        verts: Vec<SceneVertex>,
    },
    Light {
        origin: Vec3,
        radius: f32,
        color: Vec3,
        additive: bool,
    },
    Render,
}

/// A `Scene` that records submissions in order. Reserve `calls` before
/// a zero-allocation measurement so the fixture's own growth is not
/// counted.
#[derive(Clone, Debug, Default)]
pub struct RecordingScene {
    pub calls: Vec<SceneCall>,
}

impl RecordingScene {
    pub fn new() -> Self {
        Self::default()
    }

    /// Only the polygons, in order.
    pub fn polys(&self) -> Vec<(ShaderHandle, Vec<SceneVertex>)> {
        self.calls
            .iter()
            .filter_map(|c| match c {
                SceneCall::Poly { shader, verts } => Some((*shader, verts.clone())),
                _ => None,
            })
            .collect()
    }
}

impl Scene for RecordingScene {
    fn clear(&mut self) {
        self.calls.push(SceneCall::Clear);
    }

    fn add_entity(&mut self, entity: &SceneEntity) {
        self.calls.push(SceneCall::Entity(*entity));
    }

    fn add_poly(&mut self, shader: ShaderHandle, verts: &[SceneVertex]) {
        self.calls.push(SceneCall::Poly {
            shader,
            verts: verts.to_vec(),
        });
    }

    fn add_light(&mut self, origin: Vec3, radius: f32, color: Vec3, additive: bool) {
        self.calls.push(SceneCall::Light {
            origin,
            radius,
            color,
            additive,
        });
    }

    fn render(&mut self, _view: &SceneView) -> Result<(), GameFault> {
        self.calls.push(SceneCall::Render);
        Ok(())
    }

    fn light_for_point(&mut self, _point: Vec3) -> Option<PointLight> {
        None
    }

    fn in_pvs(&mut self, _a: Vec3, _b: Vec3) -> bool {
        true
    }
}

/// A world of solid half-spaces `normal . p <= dist`; point traces stop
/// on the first plane crossed (smallest fraction), stock `trace_t`
/// shaped. Calls are counted and logged.
#[derive(Clone, Debug, Default)]
pub struct PlaneWorld {
    pub planes: Vec<Plane>,
    pub traces: Vec<(Vec3, Vec3)>,
}

impl PlaneWorld {
    /// A floor at `z = height`.
    pub fn floor(height: f32) -> Self {
        Self {
            planes: vec![Plane {
                normal: [0.0, 0.0, 1.0],
                dist: height,
                kind: 2,
                signbits: 0,
            }],
            traces: Vec::new(),
        }
    }

    pub fn trace(&mut self, start: Vec3, end: Vec3) -> TraceResult {
        let _ = (start, end);
        todo!("fill: segment vs half-spaces, all_solid/start_solid, stock fraction")
    }
}

/// Stock-style world/none numbers for a fake trace result.
pub const ENTITYNUM_WORLD: i32 = 1022;
pub const ENTITYNUM_NONE: i32 = 1023;

/// Deterministic LCG for seeded property cases (no dev-dependency).
pub fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

/// Uniform f32 in `lo..hi` from [`lcg`].
pub fn lcg_f32(state: &mut u64, lo: f32, hi: f32) -> f32 {
    lo + (hi - lo) * ((lcg(state) & 0xffffff) as f32 / 16777216.0)
}

/// f32 bit equality for vertex lists.
pub fn same_bits(a: &[SceneVertex], b: &[SceneVertex]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.modulate == y.modulate
                && x.xyz
                    .iter()
                    .zip(y.xyz)
                    .all(|(p, q)| p.to_bits() == q.to_bits())
                && x.st
                    .iter()
                    .zip(y.st)
                    .all(|(p, q)| p.to_bits() == q.to_bits())
        })
}
