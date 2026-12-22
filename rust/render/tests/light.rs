//! Light at a point. The numbers are compared with C in
//! harness/checks/light-grid; here are the rules, one by one.
use render::{Lamp, Light, LightGrid, Placement, Sample, Spacing, lamps_near_box};

const UP: [u8; 2] = [0, 0];
const X: [u8; 2] = [64, 0];
const DARK: Light = Light {
    ambient: [0.0; 3],
    directed: [0.0; 3],
    toward: [0.0; 3],
};

fn sample(level: u16, angles: [u8; 2]) -> Sample {
    Sample {
        ambient: [level; 3],
        directed: [level, 0, 0],
        angles,
    }
}

/// Samples along x, ten units apart.
fn row(samples: &[Sample]) -> LightGrid {
    let sines = std::array::from_fn(|i| (i as f32 * std::f32::consts::TAU / 256.0).sin());
    let spacing = Spacing {
        origin: [0.0; 3],
        cells_per_unit: [0.1; 3],
        count: [samples.len() as u32, 1, 1],
    };
    LightGrid::new(spacing, samples.into(), 1.0, sines).unwrap()
}

#[test]
fn light_changes_evenly_between_samples() {
    let grid = row(&[sample(100, UP), sample(200, UP)]);
    assert_eq!(grid.at([0.0; 3]).ambient, [100.0; 3]);
    assert_eq!(grid.at([5.0, 0.0, 0.0]).ambient, [150.0; 3]);
    assert_eq!(grid.at([5.0, 0.0, 0.0]).directed, [150.0, 0.0, 0.0]);
    assert_eq!(grid.at([5.0, 0.0, 0.0]).toward, [0.0, 0.0, 1.0]);
}

#[test]
fn samples_in_walls_do_not_darken() {
    let grid = row(&[sample(100, UP), sample(0, X)]);
    let light = grid.at([5.0, 0.0, 0.0]);
    assert_eq!((light.ambient, light.toward), ([100.0; 3], [0.0, 0.0, 1.0]));
    assert_eq!(row(&[sample(0, UP)]).at([0.0; 3]), DARK);
}

#[test]
fn the_pattern_of_the_first_cell_repeats_before_the_grid() {
    // What C does: the cell is the first, but the place within it goes on
    let grid = row(&[sample(100, UP), sample(200, UP)]);
    assert_eq!(grid.at([-5.0, 0.0, 0.0]).ambient, [150.0; 3]);
    assert_eq!(grid.at([-10.0, 0.0, 0.0]).ambient, [100.0; 3]);
    // Behind the last sample there is no second one to mix with
    assert_eq!(grid.at([15.0, 0.0, 0.0]).ambient, [200.0; 3]);
}

#[test]
fn nonsense_coordinates_are_survived() {
    let grid = row(&[sample(100, UP), sample(200, UP)]);
    for odd in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e30, -1e30] {
        grid.at([odd, 0.0, odd]);
    }
}

#[test]
fn a_surface_is_not_lit_from_behind() {
    let grid = row(&[sample(100, UP)]);
    assert_eq!(grid.toward([0.0; 3], [0.0, 0.6, 0.8]), [0.0, 0.0, 1.0]);
    assert_eq!(grid.toward([0.0; 3], [0.0, 0.0, -1.0]), [0.0, 0.0, -1.0]);
}

#[test]
fn the_number_of_samples_has_to_fit() {
    let spacing = Spacing {
        origin: [0.0; 3],
        cells_per_unit: [1.0; 3],
        count: [2, 2, 1],
    };
    let refused = |spacing, count| {
        LightGrid::new(spacing, vec![sample(1, UP); count].into(), 1.0, [0.0; 256]).is_none()
    };
    assert!(refused(spacing, 3));
    assert!(!refused(spacing, 4));
    assert!(refused(
        Spacing {
            count: [0, 2, 1],
            ..spacing
        },
        0
    ));
}

#[test]
fn lamps_add_up_and_decide_on_the_direction() {
    let lamp = |distance| Lamp {
        at: [distance, 0.0, 0.0],
        color: [1.0, 0.5, 0.0],
        radius: 32.0,
    };
    let lit = |distance| DARK.with_lamps(32.0, [0.0; 3], [lamp(distance)].into_iter());
    assert_eq!(
        lit(32.0),
        Light {
            ambient: [32.0; 3],
            directed: [16.0, 8.0, 0.0],
            toward: [1.0, 0.0, 0.0]
        }
    );
    // No brighter than from 16 units away
    assert_eq!(lit(1.0).directed, lit(16.0).directed);
    assert_eq!(lit(0.0).directed, [64.0, 32.0, 0.0]);
}

#[test]
fn too_bright_light_keeps_its_hue() {
    let bright = Light {
        ambient: [478.0, 223.0, -32.0],
        directed: [510.0, 255.0, 0.0],
        toward: [0.0, 0.0, 1.0],
    };
    let light = bright.with_lamps(32.0, [0.0; 3], std::iter::empty());
    assert_eq!(
        (light.ambient, light.directed),
        ([255.0, 127.5, 0.0], [255.0, 127.5, 0.0])
    );
}

#[test]
fn a_turned_body_sees_a_point_in_its_own_axes() {
    let door = Placement {
        origin: [10.0, 0.0, 0.0],
        axis: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
    };
    assert_eq!(door.local([10.0, 5.0, 2.0]), [5.0, 0.0, 2.0]);
}

#[test]
fn lights_reach_a_box_within_their_radius_on_every_axis() {
    let unit_box = [[0.0; 3], [1.0; 3]];
    let lamps = [
        ([3.0, 0.5, 0.5], 2.0),      // exactly at its reach: counts
        ([3.0, 0.5, 0.5], 1.9),      // short
        ([0.5, 0.5, -2.5], 2.0),     // short below
        ([0.5, 0.5, 0.5], 0.0),      // inside
        ([f32::NAN, 0.5, 0.5], 0.0), // not a number: counts
    ];
    assert_eq!(lamps_near_box(unit_box, lamps.into_iter()), 0b11001);
}

#[test]
fn only_32_lights_have_a_bit() {
    let lamps = std::iter::repeat_n(([0.0; 3], 1.0), 40);
    assert_eq!(lamps_near_box([[0.0; 3]; 2], lamps), u32::MAX);
}
