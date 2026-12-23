//! Vertex deformation: how a material's `deformVertexes` lines push the
//! vertices of a surface about, moment by moment (wave, bulge, move), and
//! how a model is pressed flat for its shadow.
//!
//! The vertices come as the renderer batches them: positions as four floats
//! (the last is not touched), normals as four signed 16-bit numbers scaled by
//! 32767, picture coordinates as two floats. Arithmetic keeps the precision of
//! the C it answers to: clocks are doubles, table positions truncate toward
//! zero and wrap on the table size.

use crate::{Noise, TABLE_SIZE, Table, Wave};

/// The two clocks a deformation reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    /// The shader's clock in seconds (waves).
    pub shader: f64,
    /// The scene's clock in milliseconds (bulges).
    pub scene_ms: i32,
}

/// What one `deformVertexes` line does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deform {
    /// `deformVertexes wave`: push along the normal by a wave. With a
    /// frequency of zero all vertices move together; otherwise `spread` times
    /// the sum of the position shifts the wave's phase per vertex.
    Wave { wave: Wave, spread: f32 },
    /// `deformVertexes bulge`: push along the normal by a sine of the
    /// horizontal picture coordinate (`table` is sine).
    Bulge { width: f32, height: f32, speed: f32 },
    /// `deformVertexes move`: slide the whole surface along `vector` by a wave.
    Move { wave: Wave, vector: [f32; 3] },
}

fn place(position: f64) -> usize {
    (position as i64 & (TABLE_SIZE as i64 - 1)) as usize
}

fn normal_of(packed: &[i16; 4]) -> [f32; 3] {
    [
        f32::from(packed[0]) / 32767.0,
        f32::from(packed[1]) / 32767.0,
        f32::from(packed[2]) / 32767.0,
    ]
}

impl Deform {
    /// Moves `positions` for this deformation. `table` is the function table
    /// the wave reads (the wave's own for `Wave` and `Move`, sine for `Bulge`).
    /// Vertices are the shortest of the three slices.
    pub fn apply(
        &self,
        clock: Clock,
        table: &Table,
        positions: &mut [[f32; 4]],
        normals: &[[i16; 4]],
        st: &[[f32; 2]],
    ) {
        match *self {
            Deform::Wave { wave, spread } => {
                let vertices = positions.iter_mut().zip(normals);
                if wave.frequency == 0.0 {
                    let scale = wave.raw(clock.shader, table);
                    for (at, normal) in vertices {
                        push(at, normal_of(normal), scale);
                    }
                } else {
                    for (at, normal) in vertices {
                        let shift = (at[0] + at[1] + at[2]) * spread;
                        let moved = Wave {
                            phase: wave.phase + shift,
                            ..wave
                        };
                        push(at, normal_of(normal), moved.raw(clock.shader, table));
                    }
                }
            }
            Deform::Bulge {
                width,
                height,
                speed,
            } => {
                let now = f64::from(clock.scene_ms) * 0.001 * f64::from(speed);
                let per_turn =
                    f64::from((TABLE_SIZE as f64 / (core::f64::consts::PI * 2.0)) as f32);
                for ((at, normal), st) in positions.iter_mut().zip(normals).zip(st) {
                    let off = per_turn * (f64::from(st[0] * width) + now);
                    let scale = table[place(off)] * height;
                    push(at, normal_of(normal), scale);
                }
            }
            Deform::Move { wave, vector } => {
                let scale = wave.raw(clock.shader, table);
                let offset = [vector[0] * scale, vector[1] * scale, vector[2] * scale];
                for at in positions {
                    at[0] += offset[0];
                    at[1] += offset[1];
                    at[2] += offset[2];
                }
            }
        }
    }
}

/// `deformVertexes normal`: the normals of a surface wobble with the noise
/// field, so environment maps and lighting ripple while the surface itself
/// stays put.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wiggle {
    /// How far each normal component is pushed, at most.
    pub amplitude: f32,
    /// How fast the noise moves along its time axis.
    pub frequency: f32,
}

/// Where each normal component samples the noise field: the three samples
/// are taken 100 units apart along x so the components wobble independently.
const SAMPLE_SHIFT: [f32; 3] = [0.0, 100.0, 200.0];
/// Positions are shrunk a little before sampling the noise.
const SAMPLE_SHRINK: f32 = 0.98;

impl Wiggle {
    /// Rewrites the packed `normals` of the batch. Vertices are the shorter of
    /// the two slices; positions are only read.
    ///
    /// The result is brought back to about unit length with the engine's fast
    /// inverse square root (one Newton step), which falls a little short (up
    /// to about 0.2%), so the packed normals are slightly shorter than 32767.
    pub fn apply(
        &self,
        noise: &Noise,
        shader_time: f64,
        positions: &[[f32; 4]],
        normals: &mut [[i16; 4]],
    ) {
        let t = shader_time * f64::from(self.frequency);
        for (at, packed) in positions.iter().zip(normals) {
            let mut n = normal_of(packed);
            for (component, shift) in n.iter_mut().zip(SAMPLE_SHIFT) {
                // `100 + x * 0.98`: the shift is added after the scaling.
                let x = shift + at[0] * SAMPLE_SHRINK;
                let wobble = noise.get(x, at[1] * SAMPLE_SHRINK, at[2] * SAMPLE_SHRINK, t);
                *component += self.amplitude * wobble;
            }
            let scale = fast_inverse_root(n[0] * n[0] + n[1] * n[1] + n[2] * n[2]);
            *packed = [
                pack(n[0] * scale),
                pack(n[1] * scale),
                pack(n[2] * scale),
                0,
            ];
        }
    }
}

/// The engine's `Q_rsqrt`: the `0x5f3759df` estimate and one Newton step.
pub(crate) fn fast_inverse_root(number: f32) -> f32 {
    let half = number * 0.5;
    let y = f32::from_bits(0x5f37_59df_u32.wrapping_sub(number.to_bits() >> 1));
    y * (1.5 - half * y * y)
}

/// A unit component to a signed 16-bit number, rounded half away from zero
/// (zero itself goes down by a half and truncates back to zero). The
/// conversion goes through a 32-bit integer and keeps the low 16 bits, as C
/// does, so 32768 and above wrap to negative.
pub(crate) fn pack(v: f32) -> i16 {
    let rounded = v * 32767.0 + if v > 0.0 { 0.5 } else { -0.5 };
    rounded as i32 as i16
}

fn push(at: &mut [f32; 4], direction: [f32; 3], scale: f32) {
    at[0] += direction[0] * scale;
    at[1] += direction[1] * scale;
    at[2] += direction[2] * scale;
}

/// `deformVertexes projectionShadow` (`cg_shadows 3`): a model is pressed flat
/// onto the floor below it, along the light that reaches it, to draw its
/// shadow. Positions are the model's own; `axes` and `origin` place the
/// model, `floor` is the height of the floor (`shadowPlane`), `light` points
/// toward the light in the model's own axes. A light lower than 30 degrees
/// above the floor is raised to it, so shadows never get long or turn over.
pub struct FlatShadow {
    pub axes: [[f32; 3]; 3],
    pub origin: [f32; 3],
    pub floor: f32,
    pub light: [f32; 3],
}

impl FlatShadow {
    pub fn press(&self, positions: &mut [[f32; 3]]) {
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        // "Up" of the world, in the model's own axes.
        let up = [self.axes[0][2], self.axes[1][2], self.axes[2][2]];
        let height = self.origin[2] - self.floor;
        let mut light = self.light;
        let mut slope = dot(light, up);
        if slope < 0.5 {
            for (l, u) in light.iter_mut().zip(up) {
                *l += (0.5 - slope) * u;
            }
            slope = dot(light, up);
        }
        let inverse = 1.0 / slope;
        let along = light.map(|l| l * inverse);
        for p in positions {
            let h = dot(*p, up) + height;
            for (c, a) in p.iter_mut().zip(along) {
                *c -= a * h;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine() -> Table {
        let mut t = [0.0; TABLE_SIZE];
        for (i, v) in t.iter_mut().enumerate() {
            *v = (i as f64 / TABLE_SIZE as f64 * core::f64::consts::TAU).sin() as f32;
        }
        t
    }

    #[test]
    fn flat_shadow_lands_on_the_floor() {
        // A model standing 24 units above a floor at z = 0, light straight
        // above, then light from the side, which is raised to the limit.
        let mut points = [[0.0, 0.0, 0.0], [5.0, -3.0, 40.0]];
        let shadow = FlatShadow {
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            origin: [100.0, 50.0, 24.0],
            floor: 0.0,
            light: [0.0, 0.0, 1.0],
        };
        shadow.press(&mut points);
        assert_eq!(points, [[0.0, 0.0, -24.0], [5.0, -3.0, -24.0]]);

        let mut side = [[0.0, 0.0, 10.0]];
        FlatShadow {
            light: [1.0, 0.0, 0.0],
            ..shadow
        }
        .press(&mut side);
        // Light raised to (1, 0, 0.5): two units sideways per unit down.
        assert_eq!(side, [[-68.0, 0.0, -24.0]]);
    }

    #[test]
    fn packing_rounds_and_wraps() {
        assert_eq!(pack(1.0), 32767);
        assert_eq!(pack(-1.0), -32767);
        assert_eq!(pack(0.0), 0);
        // Past the 16-bit range the C conversion wraps; it does not saturate.
        assert!(pack(1.001) < 0);
    }

    #[test]
    fn wiggle_without_amplitude_renormalizes_in_place() {
        let noise = Noise::new(&[0; 512], 32767);
        let mut normals = [[0, 0, 32767, 9]];
        Wiggle {
            amplitude: 0.0,
            frequency: 1.0,
        }
        .apply(&noise, 3.0, &[[1.0, 2.0, 3.0, 0.0]], &mut normals);
        assert_eq!(normals[0][3], 0);
        assert!((i32::from(normals[0][2]) - 32767).abs() < 80);
    }

    #[test]
    fn move_adds_the_same_offset_to_every_vertex() {
        let mut table = [0.0; TABLE_SIZE];
        table.fill(1.0);
        let wave = Wave {
            base: 2.0,
            amplitude: 0.0,
            phase: 0.0,
            frequency: 1.0,
        };
        let mut at = [[1.0, 2.0, 3.0, 7.0], [0.0; 4]];
        let clock = Clock {
            shader: 0.0,
            scene_ms: 0,
        };
        Deform::Move {
            wave,
            vector: [1.0, 0.0, -1.0],
        }
        .apply(clock, &table, &mut at, &[], &[]);
        assert_eq!(at[0], [3.0, 2.0, 1.0, 7.0]);
        assert_eq!(at[1], [2.0, 0.0, -2.0, 0.0]);
    }

    #[test]
    fn bulge_pushes_along_the_normal() {
        let table = sine();
        let mut at = [[0.0; 4]];
        let normals = [[0, 0, 32767, 0]];
        // A quarter turn of the table: sine is 1, so the push is the height.
        let st = [[0.25 * core::f32::consts::TAU / 1.0, 0.0]];
        Deform::Bulge {
            width: 1.0,
            height: 4.0,
            speed: 0.0,
        }
        .apply(
            Clock {
                shader: 0.0,
                scene_ms: 0,
            },
            &table,
            &mut at,
            &normals,
            &st,
        );
        assert!((at[0][2] - 4.0).abs() < 0.01 && at[0][0] == 0.0);
    }
}
