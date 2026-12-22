//! Flares: whether a light's glint is seen, and where on the screen.
//!
//! A flare belongs to a light surface (a lamp, a corona). Each frame the
//! surface offers a point; a glint is wanted only if the point faces the
//! viewer and lands inside the picture. Arithmetic keeps the precision of the
//! C it answers to, bit for bit.

use crate::vector::{Vec3, dot, minus, roughly_unit};

/// Where a visible glint sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sighting {
    /// Screen position in whole pixels, viewport offset included.
    pub window: [f32; 2],
    /// Depth in front of the viewer, before projection.
    pub eye_depth: f32,
    /// How squarely the surface faces the viewer (one when it has no facing).
    pub fade: f32,
}

/// The view the glint is seen from.
#[derive(Clone, Copy, Debug)]
pub struct Viewpoint<'a> {
    pub origin: Vec3,
    /// World-to-eye matrix of the entity the surface belongs to, column major.
    pub model: &'a [f32; 16],
    pub projection: &'a [f32; 16],
    /// Left, bottom, width and height of the picture in pixels.
    pub viewport: [i32; 4],
}

/// `None` when the glint is not wanted: the surface turns its back, the point
/// is outside the picture (or on its edge), or rounding put it outside.
/// `facing` is the surface's outward direction; none, or all zero, means it
/// faces every way.
pub fn sight(point: Vec3, facing: Option<Vec3>, view: &Viewpoint) -> Option<Sighting> {
    let mut fade = 1.0;
    if let Some(normal) = facing.filter(|n| n.iter().any(|&c| c != 0.0)) {
        fade = dot(roughly_unit(minus(view.origin, point)), normal);
        if fade < 0.0 {
            return None;
        }
    }

    let along = |m: &[f32; 16], v: [f32; 4], i: usize| {
        v[0] * m[i] + v[1] * m[i + 4] + v[2] * m[i + 8] + v[3] * m[i + 12]
    };
    let at = [point[0], point[1], point[2], 1.0];
    let eye: [f32; 4] = core::array::from_fn(|i| along(view.model, at, i));
    let clip: [f32; 4] = core::array::from_fn(|i| along(view.projection, eye, i));

    // Not outside on any side (NaN is not outside).
    if (0..3).any(|i| clip[i] >= clip[3] || clip[i] <= -clip[3]) {
        return None;
    }

    let [left, bottom, width, height] = view.viewport;
    let pixel = |c: f32, size: i32| {
        let scaled = 0.5 * (1.0 + c / clip[3]) * size as f32;
        (f64::from(scaled) + 0.5) as i32 as f32
    };
    let (x, y) = (pixel(clip[0], width), pixel(clip[1], height));
    if x < 0.0 || x >= width as f32 || y < 0.0 || y >= height as f32 {
        return None;
    }
    Some(Sighting {
        window: [left as f32 + x, bottom as f32 + y],
        eye_depth: eye[2],
        fade,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDENTITY: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];

    fn view(origin: Vec3) -> Viewpoint<'static> {
        Viewpoint {
            origin,
            model: &IDENTITY,
            projection: &IDENTITY,
            viewport: [10, 20, 640, 480],
        }
    }

    #[test]
    fn centre_of_the_picture() {
        let s = sight([0.0, 0.0, 0.0], None, &view([0.0; 3])).unwrap();
        assert_eq!(s.window, [10.0 + 320.0, 20.0 + 240.0]);
        assert_eq!(s.fade, 1.0);
    }

    #[test]
    fn edge_is_outside() {
        assert!(sight([1.0, 0.0, 0.0], None, &view([0.0; 3])).is_none());
        assert!(sight([0.0, -1.0, 0.0], None, &view([0.0; 3])).is_none());
    }

    #[test]
    fn turned_away_is_dropped_and_zero_facing_is_not() {
        let v = view([0.0, 0.0, 10.0]);
        assert!(sight([0.0; 3], Some([0.0, 0.0, -1.0]), &v).is_none());
        assert!(sight([0.0; 3], Some([0.0, 0.0, 0.0]), &v).is_some());
        let s = sight([0.0; 3], Some([0.0, 0.0, 1.0]), &v).unwrap();
        assert!((s.fade - 1.0).abs() < 0.01);
    }
}
