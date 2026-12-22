//! From coefficients to RGBA rows: one row of MCUs at a time, each component
//! inverse transformed into a band of samples, which are then repeated to the
//! picture's resolution and converted to RGB.
use alloc::vec::Vec;

use super::{Block, Component, Message, Plane, Space, idct};

/// The samples of one component for one row of MCUs.
struct Band {
    samples: Vec<u8>,
    width: usize,
    /// How many pixels across and down each sample covers.
    across: usize,
    down: usize,
}

pub struct Bands(Vec<Band>);

impl Bands {
    pub fn new(components: &[Component], max_h: usize, max_v: usize) -> Result<Self, Message> {
        let mut bands = Vec::with_capacity(components.len());
        for component in components {
            let width = component.wide * component.dct_h;
            let size = width * component.v * component.dct_v;
            let mut samples = Vec::new();
            samples
                .try_reserve_exact(size)
                .map_err(|_| Message::OutOfMemory)?;
            samples.resize(size, 0);
            let across = max_h / (component.h * component.dct_h / 8);
            let down = max_v / (component.v * component.dct_v / 8);
            bands.push(Band {
                samples,
                width,
                across,
                down,
            });
        }
        Ok(Self(bands))
    }

    /// Inverse transforms the blocks of MCU row `row` of `rows`.
    /// `smoothing` has, for each component, the bits still missing of its
    /// first five coefficients.
    pub fn fill(
        &mut self,
        components: &[Component],
        planes: &[Plane],
        row: usize,
        rows: usize,
        smoothing: Option<&[[i32; 6]]>,
    ) {
        for (index, (component, plane)) in components.iter().zip(planes).enumerate() {
            let band = &mut self.0[index];
            // A component never scanned has no table, and comes out gray.
            let quant = component
                .quant
                .map_or([0; 64], |table| table.map(i32::from));
            let top = row * component.v;
            let block_rows = if row + 1 < rows {
                component.v
            } else {
                component.high - top
            };
            for y in top..top + block_rows {
                for x in 0..component.wide {
                    let at =
                        |x: usize, y: usize| &plane.blocks[(y - plane.first) * plane.stride + x];
                    let smoothed;
                    let block = match smoothing {
                        Some(missing) => {
                            let (left, right) =
                                (x.saturating_sub(1), (x + 1).min(component.wide - 1));
                            let (up, down) = (y.saturating_sub(1), (y + 1).min(component.high - 1));
                            let dc = [
                                at(left, up)[0],
                                at(x, up)[0],
                                at(right, up)[0],
                                at(left, y)[0],
                                at(x, y)[0],
                                at(right, y)[0],
                                at(left, down)[0],
                                at(x, down)[0],
                                at(right, down)[0],
                            ];
                            smoothed = smooth(at(x, y), dc.map(i32::from), &quant, &missing[index]);
                            &smoothed
                        }
                        None => at(x, y),
                    };
                    let start = (y - top) * component.dct_v * band.width + x * component.dct_h;
                    idct::inverse(
                        block,
                        &quant,
                        component.dct_h,
                        component.dct_v,
                        &mut band.samples[start..],
                        band.width,
                    );
                }
            }
        }
    }

    /// Writes the pixels of a row of MCUs into `rows`, `stride` bytes apart.
    pub fn convert(&self, space: Space, subtract_green: bool, rows: &mut [u8], stride: usize) {
        let sample = |band: &Band, x: usize, y: usize| {
            band.samples[y / band.down * band.width + x / band.across]
        };
        for (y, line) in rows.chunks_exact_mut(stride).enumerate() {
            for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let rgb = match space {
                    Space::Gray => {
                        let gray = sample(&self.0[0], x, y);
                        [gray; 3]
                    }
                    Space::YCbCr | Space::BgYcc => {
                        let [luma, blue, red] =
                            [0, 1, 2].map(|c| i32::from(sample(&self.0[c], x, y)));
                        from_ycc(luma, blue, red, space == Space::BgYcc)
                    }
                    _ => {
                        let [red, green, blue] = [0, 1, 2].map(|c| sample(&self.0[c], x, y));
                        if subtract_green {
                            [
                                red.wrapping_add(green) ^ 0x80,
                                green,
                                blue.wrapping_add(green) ^ 0x80,
                            ]
                        } else {
                            [red, green, blue]
                        }
                    }
                };
                pixel.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
    }
}

const fn fix(x: f64) -> i32 {
    (x * 65536.0 + 0.5) as i32
}

/// YCbCr, or its wider "big gamut" variant, to RGB, with libjpeg's 16-bit
/// fixed point and rounding.
fn from_ycc(luma: i32, blue: i32, red: i32, big_gamut: bool) -> [u8; 3] {
    let [to_red, to_blue, red_to_green, blue_to_green] = if big_gamut {
        [fix(2.804), fix(3.544), fix(1.428272572), fix(0.688272572)]
    } else {
        [fix(1.402), fix(1.772), fix(0.714136286), fix(0.344136286)]
    };
    let (blue, red) = (blue - 128, red - 128);
    let half = 1 << 15;
    let limit = |value: i32| value.clamp(0, 255) as u8;
    [
        limit(luma + ((to_red * red + half) >> 16)),
        limit(luma + ((-blue_to_green * blue + half - red_to_green * red) >> 16)),
        limit(luma + ((to_blue * blue + half) >> 16)),
    ]
}

/// Estimates the low coefficients that a progressive file has not delivered
/// yet from the DC values of the block and its eight neighbors (T.81 K.8),
/// as libjpeg does when a file ends early. `dc` runs row by row.
fn smooth(block: &Block, dc: [i32; 9], quant: &[i32; 64], missing: &[i32; 6]) -> Block {
    let mut smoothed = *block;
    let q00 = quant[0];
    let [dc1, dc2, dc3, dc4, dc5, dc6, dc7, dc8, dc9] = dc;
    let estimates = [
        (1, 1, 36, dc4 - dc6),
        (8, 2, 36, dc2 - dc8),
        (16, 3, 9, dc2 + dc8 - 2 * dc5),
        (9, 4, 5, dc1 - dc3 - dc7 + dc9),
        (2, 5, 9, dc4 + dc6 - 2 * dc5),
    ];
    for (at, coefficient, weight, difference) in estimates {
        let weight: i32 = weight;
        let bits = missing[coefficient];
        if bits == 0 || smoothed[at] != 0 {
            continue;
        }
        let q = quant[at];
        let num = weight.wrapping_mul(q00).wrapping_mul(difference);
        let limit = |prediction: i32| {
            if bits > 0 && prediction >= 1 << bits {
                (1 << bits) - 1
            } else {
                prediction
            }
        };
        let prediction = if num >= 0 {
            limit((q << 7).wrapping_add(num) / (q << 8))
        } else {
            limit((q << 7).wrapping_sub(num) / (q << 8)).wrapping_neg()
        };
        smoothed[at] = prediction as i16;
    }
    smoothed
}
