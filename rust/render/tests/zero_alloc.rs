//! Projecting marks does not allocate once it has warmed up.
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use formats::bsp::{Bsp, Lump};
use render::{MarkedWorld, Projection, Room, Shape};

struct Counting;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static GLOBAL: Counting = Counting;

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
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
    for (lump, at, size) in [(Lump::Leaves, 36, 12), (Lump::LeafSurfaces, 48, 1), (Lump::Surfaces, 49, 26)] {
        map[2 + lump as usize * 2] = at * 4;
        map[3 + lump as usize * 2] = size * 4;
    }
    map[36 + 9] = 1;
    let map: Vec<u8> = map.iter().flat_map(|n| n.to_le_bytes()).collect();
    let mut world = MarkedWorld::new(&Bsp::open(&map).unwrap()).unwrap();
    let triangle = [[-500.0, -500.0, 0.0], [0.0, 900.0, 0.0], [500.0, -500.0, 0.0]];
    world.add(0, Shape::Mesh, [triangle; 9].into_iter());

    let polygon = [[9.0, 9.0, 1.0], [9.0, -9.0, 1.0], [-9.0, -9.0, 1.0], [-9.0, 9.0, 1.0]];
    let mut go = || {
        let projection = Projection::new(&polygon, [0.0, 0.0, -20.0]).unwrap();
        world.project(&projection, true, Room { points: 384, pieces: 128 }).points().len()
    };
    assert_eq!(go(), 36);
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    for _ in 0..100 {
        go();
    }
    assert_eq!(ALLOCATIONS.load(Ordering::Relaxed), before);
}
