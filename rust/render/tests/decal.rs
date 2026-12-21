//! Impact marks on small maps. The exact numbers are compared with C by
//! harness/oracles/impact-marks.

use formats::bsp::{Bsp, Lump};
use render::{MarkedWorld, Plane, Projection, Room, Shape, Unusable, Vec3};

const PLENTY: Room = Room {
    points: 384,
    pieces: 128,
};
const FLOOR: Shape = Shape::Flat(Plane {
    normal: [0.0, 0.0, 1.0],
    dist: 0.0,
});
const DOWN: Vec3 = [0.0, 0.0, -20.0];

/// A map file with these lumps of numbers.
fn file(lumps: &[(Lump, &[i32])]) -> Vec<u8> {
    let mut header = [0_i32; 36];
    let mut body = Vec::new();
    header[1] = 46;
    for &(lump, numbers) in lumps {
        header[2 + lump as usize * 2] = ((36 + body.len()) * 4) as i32;
        header[3 + lump as usize * 2] = (numbers.len() * 4) as i32;
        body.extend_from_slice(numbers);
    }
    header
        .iter()
        .chain(&body)
        .flat_map(|n| n.to_le_bytes())
        .collect()
}

/// One leaf with all surfaces, on both sides of a plane at x = 0.
fn world(surfaces: usize) -> MarkedWorld {
    let numbers: Vec<i32> = (0..surfaces as i32).collect();
    let mut leaf = [0; 12];
    leaf[9] = surfaces as i32;
    let map = file(&[
        (Lump::Planes, &[1.0_f32.to_bits() as i32, 0, 0, 0]),
        (Lump::Nodes, &[0, -1, -1, 0, 0, 0, 0, 0, 0]),
        (Lump::Leaves, &leaf),
        (Lump::LeafSurfaces, &numbers),
        (Lump::Surfaces, &vec![0; surfaces * 26]),
    ]);
    MarkedWorld::new(&Bsp::open(&map).unwrap()).unwrap()
}

/// Around the origin, facing up.
fn big() -> [Vec3; 3] {
    [
        [-500.0, -500.0, 0.0],
        [0.0, 900.0, 0.0],
        [500.0, -500.0, 0.0],
    ]
}

/// Seen from above, in the order in which a mark goes down.
fn polygon(corners: usize, radius: f32) -> Vec<Vec3> {
    let angle = |i| i as f32 * -std::f32::consts::TAU / corners as f32;
    (0..corners)
        .map(|i| [radius * angle(i).cos(), radius * angle(i).sin(), 1.0])
        .collect()
}

fn mark(
    world: &mut MarkedWorld,
    polygon: &[Vec3],
    path: Vec3,
    meshes: bool,
    room: Room,
) -> Vec<usize> {
    let projection = Projection::new(polygon, path).unwrap();
    let pieces = world.project(&projection, meshes, room);
    assert_eq!(
        pieces.ranges().map(|r| r.len()).sum::<usize>(),
        pieces.points().len()
    );
    pieces.ranges().map(|range| range.len()).collect()
}

fn marked(world: &mut MarkedWorld) -> Vec<usize> {
    mark(world, &polygon(4, 10.0), DOWN, true, PLENTY)
}

#[test]
fn a_mark_has_the_shape_of_the_polygon() {
    let mut world = world(1);
    world.add(0, FLOOR, [big()].into_iter());
    let projection = Projection::new(&polygon(4, 10.0), DOWN).unwrap();
    let pieces = world.project(&projection, false, PLENTY);
    assert!(pieces.ranges().eq(core::iter::once(0..4)));
    for point in pieces.points() {
        assert!(
            (point[0].hypot(point[1]) - 10.0).abs() < 0.01 && point[2] == 0.0,
            "{point:?}"
        );
    }
}

#[test]
fn a_surface_in_two_leaves_is_marked_once() {
    // Both children of the node are the same leaf, and the mark spans it.
    let mut world = world(1);
    world.add(0, FLOOR, [big()].into_iter());
    assert_eq!(marked(&mut world), [4]);
    assert_eq!(marked(&mut world), [4], "nothing is left of the last one");
}

#[test]
fn surfaces_that_were_not_added_take_no_marks() {
    let mut world = world(2);
    world.add(7, FLOOR, [big()].into_iter());
    assert_eq!(marked(&mut world), []);
}

#[test]
fn flat_surfaces_have_to_face_the_polygon() {
    for (z, marks) in [(1.0, 1), (0.5, 1), (0.49, 0), (-1.0, 0)] {
        let mut world = world(1);
        let plane = Plane {
            normal: [(1.0_f32 - z * z).sqrt(), 0.0, z],
            dist: 0.0,
        };
        world.add(0, Shape::Flat(plane), [big()].into_iter());
        assert_eq!(marked(&mut world).len(), marks, "{z}");
    }
}

#[test]
fn the_second_triangle_of_a_cell_may_be_turned_further() {
    // Nearly upright, 0.07 of it facing up
    let steep = [
        [-2.0, -500.0, -30.0],
        [-2.0, 500.0, -30.0],
        [2.2, 0.0, 30.0],
    ];
    let mut world = world(1);
    world.add(0, Shape::Curved, [steep, steep].into_iter());
    assert_eq!(marked(&mut world).len(), 1);
    world.add(0, Shape::Mesh, [steep, steep].into_iter());
    assert_eq!(marked(&mut world).len(), 2);
}

#[test]
fn unwanted_meshes_still_use_up_surfaces() {
    let mut world = world(70);
    for number in 0..70 {
        let shape = if number < 60 { Shape::Mesh } else { FLOOR };
        world.add(number, shape, [big()].into_iter());
    }
    assert_eq!(
        mark(&mut world, &polygon(4, 10.0), DOWN, false, PLENTY).len(),
        4
    );
    assert_eq!(marked(&mut world).len(), 64);
}

#[test]
fn a_piece_that_does_not_fit_is_left_out_but_a_smaller_one_is_not() {
    let corner = [[0.0, 0.0, 0.0], [0.0, 900.0, 0.0], [900.0, 0.0, 0.0]];
    let mut world = world(1);
    world.add(0, FLOOR, [big(), big(), corner].into_iter());
    let mut go = |points, pieces| {
        mark(
            &mut world,
            &polygon(4, 10.0),
            DOWN,
            false,
            Room { points, pieces },
        )
    };
    assert_eq!(go(384, 128), [4, 4, 3]);
    assert_eq!(go(7, 128), [4, 3]);
    assert_eq!(go(384, 2), [4, 4]);
    assert_eq!(go(0, 128), []);
    // C wrote past the end of a buffer without room for any
    assert_eq!(go(384, 0), []);
}

#[test]
fn pieces_with_too_many_corners_are_dropped() {
    let mut world = world(1);
    world.add(0, FLOOR, [big()].into_iter());
    let mut go = |corners| mark(&mut world, &polygon(corners, 200.0), DOWN, false, PLENTY);
    assert_eq!(go(40), [40]);
    assert_eq!(go(64), []);
}

#[test]
fn no_points_no_projection() {
    assert!(Projection::new(&[], DOWN).is_none());
}

#[test]
fn a_map_that_refers_to_what_it_does_not_have_is_refused() {
    let plane: (Lump, &[i32]) = (Lump::Planes, &[0; 4]);
    let leaf = |first, count| [0, 0, 0, 0, 0, 0, 0, 0, first, count, 0, 0];
    let node = |plane, front, back| [plane, front, back, 0, 0, 0, 0, 0, 0];
    let open = |node: [i32; 9], leaf: [i32; 12]| {
        let map = file(&[
            plane,
            (Lump::Nodes, &node),
            (Lump::Leaves, &leaf),
            (Lump::LeafSurfaces, &[0]),
        ]);
        MarkedWorld::new(&Bsp::open(&map).unwrap()).err()
    };
    assert_eq!(open(node(0, -1, -1), leaf(0, 1)), None);
    assert_eq!(
        open(node(1, -1, -1), leaf(0, 1)),
        Some(Unusable::NoSuch(Lump::Planes))
    );
    assert_eq!(
        open(node(0, 1, -1), leaf(0, 1)),
        Some(Unusable::NoSuch(Lump::Nodes))
    );
    assert_eq!(
        open(node(0, -1, -2), leaf(0, 1)),
        Some(Unusable::NoSuch(Lump::Leaves))
    );
    for (first, count) in [(0, 2), (-1, 1), (0, -1), (1, 1), (i32::MAX, i32::MAX)] {
        assert_eq!(
            open(node(0, -1, -1), leaf(first, count)),
            Some(Unusable::NoSuch(Lump::LeafSurfaces))
        );
    }
}
