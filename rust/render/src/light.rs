//! The light that falls on a point: what the map compiler stored in a coarse
//! grid, and the dynamic lights of a scene on top of it.
use alloc::boxed::Box;

use crate::vector::{Vec3, dot, minus, plus, square_root, times, unit};

/// What reaches a point. Colors go up to 255, or beyond before
/// [`Light::with_lamps`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Light {
    /// From everywhere.
    pub ambient: Vec3,
    /// From one side.
    pub directed: Vec3,
    /// Where that side is. Length one, or zero where nothing is known.
    pub toward: Vec3,
}

/// A dynamic light.
#[derive(Clone, Copy, Debug)]
pub struct Lamp {
    pub at: Vec3,
    pub color: Vec3,
    pub radius: f32,
}

/// What the map compiler measured at one point of the grid. All colors zero
/// means that the point is inside a wall.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub ambient: [u16; 3],
    pub directed: [u16; 3],
    /// Angle from straight up, and angle around. 256 is a full turn.
    pub angles: [u8; 2],
}

/// Where the samples are: `count` along each axis, x first.
#[derive(Clone, Copy, Debug)]
pub struct Spacing {
    pub origin: Vec3,
    pub cells_per_unit: Vec3,
    pub count: [u32; 3],
}

pub struct LightGrid {
    spacing: Spacing,
    samples: Box<[Sample]>,
    /// What a color is divided by to get one that goes up to 255.
    color_unit: f32,
    sines: [f32; 256],
}

impl LightGrid {
    /// `None` if the samples are not as many as the spacing says. `sines` is a
    /// full turn. It comes from outside because the engine's is slightly off,
    /// and guests see that.
    pub fn new(
        spacing: Spacing,
        samples: Box<[Sample]>,
        color_unit: f32,
        sines: [f32; 256],
    ) -> Option<Self> {
        let expected = spacing
            .count
            .iter()
            .try_fold(1_usize, |all, &n| all.checked_mul(n as usize));
        let usable = !samples.is_empty() && expected == Some(samples.len());
        usable.then_some(Self {
            spacing,
            samples,
            color_unit,
            sines,
        })
    }

    /// Light between the samples around a point. Beyond the edge of the grid,
    /// the light at the edge goes on, but still changes within each cell.
    pub fn at(&self, point: Vec3) -> Light {
        let Spacing {
            origin,
            cells_per_unit,
            count,
        } = self.spacing;
        let mut light = Light {
            ambient: [0.0; 3],
            directed: [0.0; 3],
            toward: [0.0; 3],
        };
        let mut total = 0.0;

        // For each axis: how much the near and the far sample count, and how
        // far apart they are in the list. There may be no far one.
        let mut sides = [(0.0, 0.0, None); 3];
        let (mut near, mut step) = (0, 1);
        for axis in 0..3 {
            let place = (point[axis] - origin[axis]) * cells_per_unit[axis];
            let cell = round_down(place);
            let part = place - cell as f32;
            let last = count[axis] as usize - 1;
            let cell = (cell.max(0) as usize).min(last);
            sides[axis] = (1.0 - part, part, (cell < last).then_some(step));
            near += cell * step;
            step *= count[axis] as usize;
        }

        for corner in 0..8 {
            let found =
                sides
                    .iter()
                    .enumerate()
                    .try_fold((1.0, near), |(share, index), (axis, side)| {
                        let far = corner >> axis & 1 != 0;
                        Some(if far {
                            (share * side.1, index + side.2?)
                        } else {
                            (share * side.0, index)
                        })
                    });
            let Some((share, index)) = found else {
                continue;
            };
            let sample = &self.samples[index];
            if (sample.ambient, sample.directed) == ([0; 3], [0; 3]) {
                continue;
            }
            let part_of = |color: [u16; 3]| color.map(|c| share * f32::from(c) / self.color_unit);
            total += share;
            light.ambient = plus(light.ambient, part_of(sample.ambient));
            light.directed = plus(light.directed, part_of(sample.directed));
            light.toward = plus(light.toward, times(self.direction(sample.angles), share));
        }

        // Make up for samples that are in walls
        if total > 0.0 && f64::from(total) < 0.99 {
            light.ambient = times(light.ambient, 1.0 / total);
            light.directed = times(light.directed, 1.0 / total);
        }
        light.toward = unit(light.toward);
        light
    }

    /// Where the light comes from for a surface that faces `normal`: straight
    /// from the front if the grid's light comes from the side or from behind.
    pub fn toward(&self, point: Vec3, normal: Vec3) -> Vec3 {
        let toward = self.at(point).toward;
        if dot(toward, normal) > 0.2 {
            toward
        } else {
            normal
        }
    }

    fn direction(&self, [down, around]: [u8; 2]) -> Vec3 {
        let sine = |angle: u8| self.sines[usize::from(angle)];
        let cosine = |angle: u8| sine(angle.wrapping_add(64));
        [
            cosine(around) * sine(down),
            sine(around) * sine(down),
            cosine(down),
        ]
    }
}

impl Light {
    /// The light on an object: never darker than `least`, with the lamps
    /// added, and not brighter than 255.
    pub fn with_lamps(self, least: f32, point: Vec3, lamps: impl Iterator<Item = Lamp>) -> Light {
        let mut directed = self.directed;
        // The brighter a light, the more it decides on the direction
        let mut pull = times(self.toward, square_root(dot(directed, directed)));
        for lamp in lamps {
            let way = minus(lamp.at, point);
            let squared = dot(way, way);
            let inverse = if squared == 0.0 {
                0.0
            } else {
                1.0 / square_root(squared)
            };
            // Can differ from the root in the last bit; C has it like this
            let distance = squared * inverse;
            let distance = if distance < 16.0 { 16.0 } else { distance };
            let strength = 16.0 * (lamp.radius * lamp.radius) / (distance * distance);
            directed = plus(directed, times(lamp.color, strength));
            pull = plus(pull, times(times(way, inverse), strength));
        }
        Light {
            ambient: dimmed(self.ambient.map(|c| c + least)),
            directed: dimmed(directed),
            toward: unit(pull),
        }
    }
}

/// Where a moved and turned body is: the start of its own space and its axes.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub origin: Vec3,
    pub axis: [Vec3; 3],
}

impl Placement {
    /// A point of the world, in the body's own space.
    pub fn local(&self, point: Vec3) -> Vec3 {
        let way = minus(point, self.origin);
        self.axis.map(|axis| dot(way, axis))
    }
}

/// Which dynamic lights may reach a box of a body's own space, one bit per
/// light in order. A light is given by its place in that space and its reach;
/// it counts unless it is farther than its reach from the box along some
/// axis, so a light whose place is not a number counts. Only the first 32
/// lights have a bit.
pub fn lamps_near_box(bounds: [Vec3; 2], lamps: impl Iterator<Item = (Vec3, f32)>) -> u32 {
    let [least, most] = bounds;
    lamps
        .take(32)
        .enumerate()
        .filter(|&(_, (at, reach))| {
            let beyond = |gap: f32| gap > reach;
            !(0..3).any(|j| beyond(at[j] - most[j]) || beyond(least[j] - at[j]))
        })
        .fold(0, |bits, (i, _)| bits | 1 << i)
}

/// Which light probe stands for a point: the nearest one, counted from 1, or 0
/// when none is nearer than `within` (a squared distance). A tie goes to the
/// earlier probe; a probe whose place is not a number is never nearer.
pub fn nearest_probe(point: Vec3, within: f32, probes: impl Iterator<Item = Vec3>) -> usize {
    let mut shortest = within;
    let mut nearest = 0;
    for (i, at) in probes.enumerate() {
        let way = minus(point, at);
        let length = dot(way, way);
        if shortest > length {
            shortest = length;
            nearest = i + 1;
        }
    }
    nearest
}

/// No part above 255, in the same hue.
fn dimmed(color: Vec3) -> Vec3 {
    let most = color
        .into_iter()
        .reduce(|a, b| if a > b { a } else { b })
        .unwrap_or(0.0);
    if most > 255.0 {
        times(color, 255.0 / most)
    } else {
        color
    }
}

/// To the next integer below. `core` has no `floor` yet.
fn round_down(value: f32) -> i32 {
    let toward_zero = value as i32;
    if toward_zero as f32 > value {
        toward_zero.saturating_sub(1)
    } else {
        toward_zero
    }
}
