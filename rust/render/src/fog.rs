//! Fog: the vectors a surface's fog is measured with.
use crate::vector::Vec3;

/// Where a surface and the camera stand, for the fog around them.
#[derive(Clone, Copy, Debug)]
pub struct FogSpot {
    /// The surface's model matrix (16 floats); its z row of axes is read.
    pub model: [f32; 16],
    /// The surface's origin, axes and the eye's position in its space.
    pub origin: Vec3,
    pub axes: [Vec3; 3],
    pub eye: Vec3,
    /// The view's origin and forward axis.
    pub view_origin: Vec3,
    pub view_forward: Vec3,
}

/// The fog volume: its scale along the view, and its surface plane if it has one.
#[derive(Clone, Copy, Debug)]
pub struct Fog {
    pub scale: f32,
    pub plane: Option<[f32; 4]>,
}

/// How far into the fog a point is looking along, and how deep below its surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogVectors {
    pub distance: [f32; 4],
    /// None for a fog without a surface: the depth is not used there.
    pub depth: Option<[f32; 4]>,
    /// The eye's depth: 1 (inside) for a fog without a surface.
    pub eye_t: f32,
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

impl Fog {
    /// The vectors for one surface. Sums run in the order the renderer always
    /// has, the picture's rounding depends on it.
    pub fn vectors(&self, at: &FogSpot) -> FogVectors {
        let local = [
            at.origin[0] - at.view_origin[0],
            at.origin[1] - at.view_origin[1],
            at.origin[2] - at.view_origin[2],
        ];
        let s = self.scale;
        let distance = [
            -at.model[2] * s,
            -at.model[6] * s,
            -at.model[10] * s,
            dot(local, at.view_forward) * s,
        ];
        let Some(p) = self.plane else {
            return FogVectors {
                distance,
                depth: None,
                eye_t: 1.0,
            };
        };
        let n = [p[0], p[1], p[2]];
        let depth = [
            dot(n, at.axes[0]),
            dot(n, at.axes[1]),
            dot(n, at.axes[2]),
            -p[3] + dot(at.origin, n),
        ];
        let eye_t = dot(at.eye, [depth[0], depth[1], depth[2]]) + depth[3];
        FogVectors {
            distance,
            depth: Some(depth),
            eye_t,
        }
    }

    /// The fog's (s, t) at each point of a batch: s is how far the line of sight is
    /// in the fog, t how deep the point is below its surface (cut at the fog plane
    /// when the eye is outside). Arithmetic widths follow the renderer: the cut
    /// distance is worked in double precision, the rest in single.
    pub fn coords(&self, at: &FogSpot, points: &[[f32; 4]], out: &mut [[f32; 2]]) {
        let v = self.vectors(at);
        let mut distance = v.distance;
        let depth = v.depth.unwrap_or([0.0; 4]);
        let eye_outside = v.eye_t < 0.0;
        distance[3] += 1.0 / 512.0;
        let (d3, e3) = (
            [distance[0], distance[1], distance[2]],
            [depth[0], depth[1], depth[2]],
        );
        for (p, st) in points.iter().zip(out.iter_mut()) {
            let p3 = [p[0], p[1], p[2]];
            let s = dot(p3, d3) + distance[3];
            let t = dot(p3, e3) + depth[3];
            let t = if eye_outside {
                if t < 1.0 {
                    1.0 / 32.0
                } else {
                    (1.0 / 32.0 + 30.0 / 32.0 * f64::from(t) / f64::from(t - v.eye_t)) as f32
                }
            } else if t < 0.0 {
                1.0 / 32.0
            } else {
                31.0 / 32.0
            };
            *st = [s, t];
        }
    }
}

/// How much of a color fog swallows: the density table the renderer fills at
/// start, read at a point's fog (s, t).
pub struct Density<'a>(pub &'a [f32]);

impl Density<'_> {
    /// Density 0 to 1 at (s, t). Short of the fog, or above its surface, none;
    /// inside a partly clipped fog the distance is scaled by depth; the table
    /// is read at eighths of its range, the last of it from 1/8 on.
    pub fn at(&self, s: f32, t: f32) -> f32 {
        let mut s = (f64::from(s) - 1.0 / 512.0) as f32;
        if s < 0.0 || t < 1.0 / 32.0 {
            return 0.0;
        }
        if t < 31.0 / 32.0 {
            s *= (t - 1.0 / 32.0) / (30.0 / 32.0);
        }
        s *= 8.0;
        if s > 1.0 {
            s = 1.0;
        }
        // float to int saturates: NaN reads the first entry
        self.0[(s * (self.0.len() - 1) as f32) as usize]
    }

    /// Fades the red, green and blue of each color (RGBA bytes) by what the fog
    /// leaves of it at the same point's (s, t). Bytes are scaled in single
    /// precision and cut, not rounded.
    pub fn fade(&self, st: &[[f32; 2]], colors: &mut [[u8; 4]]) {
        for (st, c) in st.iter().zip(colors.iter_mut()) {
            let keep = (1.0 - f64::from(self.at(st[0], st[1]))) as f32;
            for b in &mut c[..3] {
                *b = (f32::from(*b) * keep) as u8;
            }
        }
    }
}

/// What is asked to be inside a fog volume: a ball (sprites and models) or the
/// box around a polygon. The two are tested differently: a ball only grazing a
/// volume's side is outside it, a polygon's box touching it is inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Extent {
    Ball { center: Vec3, radius: f32 },
    Span { low: Vec3, high: Vec3 },
}

impl Extent {
    /// The ball around a model frame's box `[low, high]`, the frame placed at
    /// `origin`: centered half way, as wide as half the diagonal.
    pub fn ball_around(origin: Vec3, frame: [Vec3; 2], sqrt: impl Fn(f32) -> f32) -> Extent {
        let [low, high] = frame;
        let diagonal: Vec3 = core::array::from_fn(|j| high[j] - low[j]);
        let center = core::array::from_fn(|j| origin[j] + (low[j] + 0.5 * diagonal[j]));
        Extent::Ball {
            center,
            radius: 0.5 * sqrt(dot(diagonal, diagonal)),
        }
    }

    /// The box around a polygon's corners; None without corners. A NaN never
    /// widens the box (no comparison with it holds).
    pub fn span_of(mut corners: impl Iterator<Item = Vec3>) -> Option<Extent> {
        let first = corners.next()?;
        let (low, high) = corners.fold((first, first), |(mut low, mut high), p| {
            for j in 0..3 {
                if p[j] < low[j] {
                    low[j] = p[j];
                }
                if p[j] > high[j] {
                    high[j] = p[j];
                }
            }
            (low, high)
        });
        Some(Extent::Span { low, high })
    }

    /// Whether the volume `[low, high]` holds it. Written as the exclusions the
    /// renderer tests, so a NaN ball is held by any volume and a NaN box by none.
    fn inside(&self, volume: &[Vec3; 2]) -> bool {
        let [v_low, v_high] = volume;
        match *self {
            Extent::Ball { center, radius } => (0..3).all(|j| {
                not_at_or_past(center[j] - radius, v_high[j])
                    && not_at_or_past(v_low[j], center[j] + radius)
            }),
            Extent::Span { low, high } => {
                (0..3).all(|j| high[j] >= v_low[j] && low[j] <= v_high[j])
            }
        }
    }
}

/// `a` is not at or past `b`; NaN on either side is never at or past (the
/// renderer's exclusion tests then fail, and the ball counts as inside).
fn not_at_or_past(a: f32, b: f32) -> bool {
    !matches!(
        a.partial_cmp(&b),
        Some(core::cmp::Ordering::Greater | core::cmp::Ordering::Equal)
    )
}

/// Which fog volume holds `extent`: the number of the first of `volumes` that
/// does, counting from 1, or 0 for none. The order of the map's fogs decides
/// where volumes overlap.
pub fn fog_holding(volumes: impl IntoIterator<Item = [Vec3; 2]>, extent: &Extent) -> usize {
    volumes
        .into_iter()
        .position(|v| extent.inside(&v))
        .map_or(0, |i| i + 1)
}

#[cfg(test)]
mod holding_tests {
    use super::*;

    const UNIT: [Vec3; 2] = [[0.0; 3], [10.0; 3]];

    #[test]
    fn ball_grazing_is_outside_box_touching_is_inside() {
        let ball = Extent::Ball {
            center: [15.0, 5.0, 5.0],
            radius: 5.0,
        };
        assert_eq!(fog_holding([UNIT], &ball), 0);
        let span = Extent::Span {
            low: [10.0, 5.0, 5.0],
            high: [12.0, 6.0, 6.0],
        };
        assert_eq!(fog_holding([UNIT], &span), 1);
    }

    #[test]
    fn first_volume_wins_and_nan_ball_is_held() {
        let far = [[100.0; 3], [200.0; 3]];
        let ball = Extent::Ball {
            center: [5.0; 3],
            radius: 1.0,
        };
        assert_eq!(fog_holding([far, UNIT, UNIT], &ball), 2);
        let nan = Extent::Ball {
            center: [f32::NAN; 3],
            radius: 1.0,
        };
        assert_eq!(fog_holding([far], &nan), 1);
        assert_eq!(Extent::span_of(core::iter::empty()), None);
    }
}
