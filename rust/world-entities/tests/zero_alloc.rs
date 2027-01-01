//! Steady-state team pushing allocates nothing once the scratch
//! buffers are warm. A thread-local counting allocator (the
//! collision/audio zero-alloc precedent) pins it; the fake world's
//! call log is pre-reserved so its growth is not measured.
mod common;

use common::{BoxEnt, BoxWorld};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use world_entities::{MoverDelta, PushScratch, try_push_mover_team};

struct CountingAlloc;

thread_local! {
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCS.set(ALLOCS.get() + 1);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[test]
fn scratch_reuse_allocates_nothing_after_warmup() {
    let mut world = BoxWorld::new(8);
    let plat = world.add(
        1,
        BoxEnt::new([0.0, 0.0, 0.0], [-64.0, -64.0, -8.0], [64.0, 64.0, 0.0]),
    );
    let mut rider = BoxEnt::new([0.0, 0.0, 16.0], [-16.0; 3], [16.0; 3]);
    rider.pushable = true;
    rider.ground = Some(plat);
    let rider = world.add(2, rider);
    world.log.reserve(4096);
    let mut scratch = PushScratch::new();
    let push = |world: &mut BoxWorld, scratch: &mut PushScratch<_>| {
        let ent = *world.ent(plat);
        let part = MoverDelta {
            mover: plat,
            origin: ent.origin,
            angles: ent.angles,
            translation: [0.0, 0.0, 10.0],
            rotation: [0.0; 3],
            mins: ent.mins,
            maxs: ent.maxs,
            absmin: ent.absmin(),
            absmax: ent.absmax(),
            stop_on_contact: false,
        };
        try_push_mover_team(&[part], world, scratch)
    };
    // Warmup: scratch buffers reach steady-state capacity.
    for _ in 0..3 {
        assert_eq!(push(&mut world, &mut scratch), Ok(()));
    }
    world.log.clear();
    ALLOCS.set(0);
    assert_eq!(push(&mut world, &mut scratch), Ok(()));
    assert_eq!(ALLOCS.get(), 0, "steady-state push allocated");
    assert_eq!(world.ent(rider).origin[2], 56.0);
}
