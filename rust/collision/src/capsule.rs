//! Capsule-vs-capsule position testing and sweeping.
use crate::map::CONTENTS_BODY;
use crate::patch::CLIP_EPSILON;
use crate::sweep::Trace;
use crate::vector::{Bounds, Vec3, approx_root};

const RADIUS_EPSILON: f32 = 1.0;

#[derive(Clone, Copy, Debug)]
pub(crate) struct CapsuleSpec {
    pub(crate) radius: f32,
    pub(crate) half_height: f32,
    pub(crate) offset: Vec3,
}

impl CapsuleSpec {
    pub(crate) fn from_half_extents(half: Vec3) -> Self {
        let radius = if half[0] > half[2] { half[2] } else { half[0] };
        let half_height = half[2];
        Self {
            radius,
            half_height,
            offset: Vec3([0.0, 0.0, half_height - radius]),
        }
    }

    pub(crate) fn from_half_extents_rotated(half: Vec3, axes: &[Vec3; 3]) -> Self {
        let radius = if half[0] > half[2] { half[2] } else { half[0] };
        let half_height = half[2];
        let t = half_height - radius;
        // Preserves Q3's sign quirk in CM_TransformedBoxTrace: matrix[1] is already
        // negated by CreateRotationMatrix, yet sphere.offset[1] negates it again.
        let offset = Vec3([axes[0][2] * t, -axes[1][2] * t, axes[2][2] * t]);
        Self {
            radius,
            half_height,
            offset,
        }
    }
}

pub(crate) fn test_capsule_pair(
    start: Vec3,
    mover: CapsuleSpec,
    target_bounds: Bounds,
    mut trace: Trace,
) -> Trace {
    let mut top = start + mover.offset;
    let bottom = start - mover.offset;
    let (offset, sym) = target_bounds.centered();
    let half_width = sym.maxs[0];
    let half_height = sym.maxs[2];
    let radius = if half_width > half_height {
        half_height
    } else {
        half_width
    };
    let offs = half_height - radius;

    let combined = mover.radius + radius;
    let r_sq = combined * combined;

    let mut p1 = offset;
    p1.0[2] += offs;
    let mut p2 = offset;
    p2.0[2] -= offs;

    for candidate in [p1 - top, p1 - bottom, p2 - top, p2 - bottom] {
        if candidate.length_squared() < r_sq {
            trace.start_solid = true;
            trace.all_solid = true;
            trace.fraction = 0.0;
        }
    }

    // Preserves C's ordering check (`>= p1[2] && <= p2[2]`).
    if (top[2] >= p1[2] && top[2] <= p2[2]) || (bottom[2] >= p1[2] && bottom[2] <= p2[2]) {
        top.0[2] = 0.0;
        p1.0[2] = 0.0;
        if (top - p1).length_squared() < r_sq {
            trace.start_solid = true;
            trace.all_solid = true;
            trace.fraction = 0.0;
        }
    }

    trace
}

pub(crate) fn sweep_capsule_pair(
    start: Vec3,
    end: Vec3,
    swept_bounds: Bounds,
    mover: CapsuleSpec,
    target_bounds: Bounds,
    model_origin: Vec3,
    mut trace: Trace,
) -> Trace {
    if !swept_bounds.overlaps(&target_bounds.grown(RADIUS_EPSILON)) {
        return trace;
    }

    let start_top = start + mover.offset;
    let start_bottom = start - mover.offset;
    let end_top = end + mover.offset;
    let end_bottom = end - mover.offset;

    let (offset, sym) = target_bounds.centered();
    let half_width = sym.maxs[0];
    let half_height = sym.maxs[2];
    let target_radius = if half_width > half_height {
        half_height
    } else {
        half_width
    };
    let offs = half_height - target_radius;

    let mut top = offset;
    top.0[2] += offs;
    let mut bottom = offset;
    bottom.0[2] -= offs;

    let radius = target_radius + mover.radius;

    if start[0] != end[0] || start[1] != end[1] {
        let h = half_height + mover.half_height - radius;
        if h > 0.0 {
            trace = sweep_vertical_cylinder(offset, radius, h, start, end, model_origin, trace);
        }
    }

    trace = sweep_sphere(top, radius, start_bottom, end_bottom, model_origin, trace);
    sweep_sphere(bottom, radius, start_top, end_top, model_origin, trace)
}

fn segment_distance_sq(point: Vec3, a: Vec3, b: Vec3, dir: Vec3) -> f32 {
    let proj = a.along(dir, (point - a).dot(dir));
    for axis in 0..3 {
        if (proj[axis] > a[axis] && proj[axis] > b[axis])
            || (proj[axis] < a[axis] && proj[axis] < b[axis])
        {
            let diff =
                if f64::from(proj[axis] - a[axis]).abs() < f64::from(proj[axis] - b[axis]).abs() {
                    point - a
                } else {
                    point - b
                };
            return diff.length_squared();
        }
    }
    (point - proj).length_squared()
}

fn sweep_sphere(
    origin: Vec3,
    radius: f32,
    start: Vec3,
    end: Vec3,
    model_origin: Vec3,
    mut trace: Trace,
) -> Trace {
    let r_sq = radius * radius;
    if (start - origin).length_squared() < r_sq {
        trace.fraction = 0.0;
        trace.start_solid = true;
        if (end - origin).length_squared() < r_sq {
            trace.all_solid = true;
        }
        return trace;
    }

    let (dir, length) = (end - start).normalized();
    let l1 = segment_distance_sq(origin, start, end, dir);
    let l2 = (end - origin).length_squared();
    let expanded_eps = f64::from(radius) + CLIP_EPSILON;
    if l1 >= r_sq && f64::from(l2) > expanded_eps * expanded_eps {
        return trace;
    }

    let v1 = start - origin;
    let b = 2.0 * dir.dot(v1);
    let r_plus = radius + RADIUS_EPSILON;
    let c = v1.length_squared() - r_plus * r_plus;
    let disc = b * b - 4.0 * c;
    if disc > 0.0 {
        let sqrtd = approx_root(disc);
        let mut frac = (-b - sqrtd) * 0.5;
        if frac < 0.0 {
            frac = 0.0;
        } else {
            frac /= length;
        }
        if frac < trace.fraction {
            trace.fraction = frac;
            let intersection = start.along(end - start, frac);
            let normal = (intersection - origin) * (1.0 / r_plus);
            trace.plane.normal = normal;
            trace.plane.dist = normal.dot(model_origin + intersection);
            trace.contents = CONTENTS_BODY;
        }
    }
    trace
}

fn sweep_vertical_cylinder(
    origin: Vec3,
    radius: f32,
    half_height: f32,
    start: Vec3,
    end: Vec3,
    model_origin: Vec3,
    mut trace: Trace,
) -> Trace {
    let start2 = Vec3([start[0], start[1], 0.0]);
    let end2 = Vec3([end[0], end[1], 0.0]);
    let org2 = Vec3([origin[0], origin[1], 0.0]);
    let r_sq = radius * radius;

    if start[2] <= origin[2] + half_height
        && start[2] >= origin[2] - half_height
        && (start2 - org2).length_squared() < r_sq
    {
        trace.fraction = 0.0;
        trace.start_solid = true;
        if (end2 - org2).length_squared() < r_sq {
            trace.all_solid = true;
        }
        return trace;
    }

    let (dir, length) = (end2 - start2).normalized();
    let l1 = segment_distance_sq(org2, start2, end2, dir);
    let l2 = (end2 - org2).length_squared();
    let expanded_eps = f64::from(radius) + CLIP_EPSILON;
    if l1 >= r_sq && f64::from(l2) > expanded_eps * expanded_eps {
        return trace;
    }

    let v1 = start - origin;
    let b = 2.0 * (v1[0] * dir[0] + v1[1] * dir[1]);
    let r_plus = radius + RADIUS_EPSILON;
    let c = v1[0] * v1[0] + v1[1] * v1[1] - r_plus * r_plus;
    let disc = b * b - 4.0 * c;
    if disc > 0.0 {
        let sqrtd = approx_root(disc);
        let mut frac = (-b - sqrtd) * 0.5;
        if frac < 0.0 {
            frac = 0.0;
        } else {
            frac /= length;
        }
        if frac < trace.fraction {
            let intersection = start.along(end - start, frac);
            if intersection[2] <= origin[2] + half_height
                && intersection[2] >= origin[2] - half_height
            {
                trace.fraction = frac;
                let mut normal_dir = intersection - origin;
                normal_dir.0[2] = 0.0;
                let normal = normal_dir * (1.0 / r_plus);
                trace.plane.normal = normal;
                trace.plane.dist = normal.dot(model_origin + intersection);
                trace.contents = CONTENTS_BODY;
            }
        }
    }
    trace
}
