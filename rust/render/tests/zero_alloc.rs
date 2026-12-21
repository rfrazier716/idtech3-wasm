//! Projecting marks does not allocate once it has warmed up.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use formats::bsp::{Bsp, Lump};
use render::{MarkedWorld, Projection, Room, Shape};

struct Counting;

thread_local! {
    /// Allocations of each thread on its own. The harness's main thread allocates
    /// (its channel and waker) at the moment it starts to wait for the test, which
    /// can be in the middle of the measurement; a count of the whole process then
    /// fails at random. The code under test is `no_std` and starts no threads.
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: Counting = Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.set(ALLOCATIONS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }
}

#[test]
fn marks_do_not_allocate() {
    // No nodes, and one leaf with one surface
    let mut map = vec![0_i32; 36 + 12 + 1 + 26];
    map[1] = 46;
    for (lump, at, size) in [
        (Lump::Leaves, 36, 12),
        (Lump::LeafSurfaces, 48, 1),
        (Lump::Surfaces, 49, 26),
    ] {
        map[2 + lump as usize * 2] = at * 4;
        map[3 + lump as usize * 2] = size * 4;
    }
    map[36 + 9] = 1;
    let map: Vec<u8> = map.iter().flat_map(|n| n.to_le_bytes()).collect();
    let mut world = MarkedWorld::new(&Bsp::open(&map).unwrap()).unwrap();
    let triangle = [
        [-500.0, -500.0, 0.0],
        [0.0, 900.0, 0.0],
        [500.0, -500.0, 0.0],
    ];
    world.add(0, Shape::Mesh, [triangle; 9].into_iter());

    let polygon = [
        [9.0, 9.0, 1.0],
        [9.0, -9.0, 1.0],
        [-9.0, -9.0, 1.0],
        [-9.0, 9.0, 1.0],
    ];
    let mut go = || {
        let projection = Projection::new(&polygon, [0.0, 0.0, -20.0]).unwrap();
        world
            .project(
                &projection,
                true,
                Room {
                    points: 384,
                    pieces: 128,
                },
            )
            .points()
            .len()
    };
    assert_eq!(go(), 36);
    let before = ALLOCATIONS.get();
    assert!(before > 0, "the setup allocates; is this thread counted?");
    for _ in 0..100 {
        go();
    }
    assert_eq!(ALLOCATIONS.get(), before);
}
