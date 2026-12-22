//! Vertex deformation: how a material's `deformVertexes` lines push the
//! vertices of a surface about, moment by moment (wave, bulge, move).
//!
//! The vertices come as the renderer batches them: positions as four floats
//! (the last is not touched), normals as four signed 16-bit numbers scaled by
//! 32767, picture coordinates as two floats. Arithmetic keeps the precision of
//! the C it answers to: clocks are doubles, table positions truncate toward
//! zero and wrap on the table size.

use crate::{TABLE_SIZE, Table, Wave};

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

fn push(at: &mut [f32; 4], direction: [f32; 3], scale: f32) {
    at[0] += direction[0] * scale;
    at[1] += direction[1] * scale;
    at[2] += direction[2] * scale;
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
