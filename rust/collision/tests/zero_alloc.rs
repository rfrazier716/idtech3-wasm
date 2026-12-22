//! Verifies zero heap allocations in steady-state collision queries.
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use collision::{BOX, Bounds, CONTENTS_BODY, Pose, Rules, Scratch, Space, Sweep, Vec3};

struct CountingAlloc;

thread_local! {
    /// Allocations of each thread on its own. The harness's main thread allocates
    /// (its channel and waker) at the moment it starts to wait for the test, which
    /// can be in the middle of the measurement; a count of the whole process then
    /// fails at random. The code under test is `no_std` and starts no threads.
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

fn minimal_bsp() -> Vec<u8> {
    let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());
    lumps[0] = b"{\"classname\" \"worldspawn\"}\n\0".to_vec();

    // 1 shader: surface_flags = 0x10, contents = 1
    lumps[1].extend_from_slice(&[0u8; 64]);
    lumps[1].extend_from_slice(&0x10_i32.to_le_bytes());
    lumps[1].extend_from_slice(&1_i32.to_le_bytes());

    let mut planes = Vec::<([f32; 3], f32)>::new();
    let mut add_plane = |n: [f32; 3], d: f32| -> i32 {
        let idx = planes.len() as i32;
        planes.push((n, d));
        idx
    };
    let split = add_plane([1.0, 0.0, 0.0], 0.0);

    let mut brush_sides = Vec::<(i32, i32)>::new();
    let mut brushes = Vec::<(i32, i32, i32)>::new();
    let mut add_box = |mins: [f32; 3], maxs: [f32; 3]| -> i32 {
        let first = brush_sides.len() as i32;
        for (n, d) in [
            ([-1.0, 0.0, 0.0], -mins[0]),
            ([1.0, 0.0, 0.0], maxs[0]),
            ([0.0, -1.0, 0.0], -mins[1]),
            ([0.0, 1.0, 0.0], maxs[1]),
            ([0.0, 0.0, -1.0], -mins[2]),
            ([0.0, 0.0, 1.0], maxs[2]),
        ] {
            let p = add_plane(n, d);
            brush_sides.push((p, 0));
        }
        let idx = brushes.len() as i32;
        brushes.push((first, 6, 0));
        idx
    };

    let wall = add_box([100.0, -64.0, -64.0], [132.0, 64.0, 64.0]);
    let sub_box = add_box([-16.0, -16.0, -16.0], [16.0, 16.0, 16.0]);

    for &(n, d) in &planes {
        for c in n {
            lumps[2].extend_from_slice(&c.to_le_bytes());
        }
        lumps[2].extend_from_slice(&d.to_le_bytes());
    }

    // 1 node splitting into leaf 0 and leaf 1
    lumps[3].extend_from_slice(&split.to_le_bytes());
    lumps[3].extend_from_slice(&(-1_i32).to_le_bytes());
    lumps[3].extend_from_slice(&(-2_i32).to_le_bytes());
    lumps[3].extend_from_slice(&[0u8; 24]);

    // 2 leaves
    for (cluster, area, fs, ns, fb, nb) in [
        (0_i32, 0_i32, 0_i32, 1_i32, 0_i32, 1_i32),
        (1, 1, 0, 1, 0, 0),
    ] {
        lumps[4].extend_from_slice(&cluster.to_le_bytes());
        lumps[4].extend_from_slice(&area.to_le_bytes());
        lumps[4].extend_from_slice(&[0u8; 24]);
        lumps[4].extend_from_slice(&fs.to_le_bytes());
        lumps[4].extend_from_slice(&ns.to_le_bytes());
        lumps[4].extend_from_slice(&fb.to_le_bytes());
        lumps[4].extend_from_slice(&nb.to_le_bytes());
    }
    lumps[5].extend_from_slice(&0_i32.to_le_bytes());
    lumps[6].extend_from_slice(&wall.to_le_bytes());

    // 2 models
    for (mins, maxs, fs, ns, fb, nb) in [
        ([-256.0_f32; 3], [256.0_f32; 3], 0, 0, 0, 0),
        ([-16.0_f32; 3], [16.0_f32; 3], 0, 0, sub_box, 1),
    ] {
        for c in mins {
            lumps[7].extend_from_slice(&c.to_le_bytes());
        }
        for c in maxs {
            lumps[7].extend_from_slice(&c.to_le_bytes());
        }
        for v in [fs, ns, fb, nb] {
            lumps[7].extend_from_slice(&v.to_le_bytes());
        }
    }

    for &(first, count, shader) in &brushes {
        for v in [first, count, shader] {
            lumps[8].extend_from_slice(&v.to_le_bytes());
        }
    }
    for &(plane, shader) in &brush_sides {
        lumps[9].extend_from_slice(&plane.to_le_bytes());
        lumps[9].extend_from_slice(&shader.to_le_bytes());
    }

    let patch_pts = [
        [-64.0_f32, -64.0, 0.0],
        [0.0, -64.0, 32.0],
        [64.0, -64.0, 0.0],
        [-64.0, 0.0, 0.0],
        [0.0, 0.0, 32.0],
        [64.0, 0.0, 0.0],
        [-64.0, 64.0, 0.0],
        [0.0, 64.0, 32.0],
        [64.0, 64.0, 0.0],
    ];
    for xyz in patch_pts {
        for c in xyz {
            lumps[10].extend_from_slice(&c.to_le_bytes());
        }
        lumps[10].extend_from_slice(&[0u8; 32]);
    }
    lumps[13].extend_from_slice(&0_i32.to_le_bytes());
    lumps[13].extend_from_slice(&(-1_i32).to_le_bytes());
    lumps[13].extend_from_slice(&2_i32.to_le_bytes());
    lumps[13].extend_from_slice(&0_i32.to_le_bytes());
    lumps[13].extend_from_slice(&[0u8; 80]);
    lumps[13].extend_from_slice(&3_i32.to_le_bytes());
    lumps[13].extend_from_slice(&3_i32.to_le_bytes());

    let mut out = Vec::new();
    out.extend_from_slice(b"IBSP");
    out.extend_from_slice(&46_i32.to_le_bytes());
    let mut offset = 8 + 17 * 8;
    for lump in &lumps {
        out.extend_from_slice(&(offset as i32).to_le_bytes());
        out.extend_from_slice(&(lump.len() as i32).to_le_bytes());
        offset += lump.len();
    }
    for lump in &lumps {
        out.extend_from_slice(lump);
    }
    out
}

#[test]
fn steady_state_queries_do_zero_allocations() {
    let bytes = minimal_bsp();
    let mut space = Space::new();
    let mut scratch = Scratch::new();
    space.load(&bytes, &mut scratch).unwrap();
    space.set_temp_box(
        Bounds {
            mins: Vec3([-8.0; 3]),
            maxs: Vec3([8.0; 3]),
        },
        false,
    );

    let rules = Rules::default();
    let player_box = Bounds {
        mins: Vec3([-15.0, -15.0, -24.0]),
        maxs: Vec3([15.0, 15.0, 32.0]),
    };
    let mut leaves = [0usize; 32];

    let before = ALLOCS.get();
    assert!(before > 0, "the setup allocates; is this thread counted?");
    for _ in 0..50 {
        let out = space
            .sweep(
                0,
                Sweep {
                    start: Vec3([0.0, 0.0, 0.0]),
                    end: Vec3([200.0, 0.0, 0.0]),
                    bounds: player_box,
                    mask: 1,
                    capsule: false,
                },
                rules,
                &mut scratch,
            )
            .unwrap();
        assert!(out.trace.fraction < 1.0);

        let _ = space
            .sweep(
                0,
                Sweep {
                    start: Vec3([0.0, 0.0, 100.0]),
                    end: Vec3([0.0, 0.0, -100.0]),
                    bounds: Bounds::default(),
                    mask: 1,
                    capsule: false,
                },
                rules,
                &mut scratch,
            )
            .unwrap();

        let _ = space
            .sweep(
                0,
                Sweep {
                    start: Vec3([0.0, 0.0, 80.0]),
                    end: Vec3([150.0, 0.0, -20.0]),
                    bounds: player_box,
                    mask: 1,
                    capsule: true,
                },
                rules,
                &mut scratch,
            )
            .unwrap();

        let _ = space
            .sweep(
                BOX,
                Sweep {
                    start: Vec3([-40.0, 0.0, 0.0]),
                    end: Vec3([40.0, 0.0, 0.0]),
                    bounds: player_box,
                    mask: CONTENTS_BODY,
                    capsule: true,
                },
                rules,
                &mut scratch,
            )
            .unwrap();

        let _ = space
            .sweep(
                0,
                Sweep {
                    start: Vec3([110.0, 0.0, 0.0]),
                    end: Vec3([110.0, 0.0, 0.0]),
                    bounds: player_box,
                    mask: 1,
                    capsule: false,
                },
                rules,
                &mut scratch,
            )
            .unwrap();

        let pose = Pose {
            origin: Vec3([50.0, 0.0, 0.0]),
            axes: Some([
                Vec3([0.0, 1.0, 0.0]),
                Vec3([1.0, 0.0, 0.0]),
                Vec3([0.0, 0.0, 1.0]),
            ]),
        };
        let _ = space
            .sweep_transformed(
                1,
                Sweep {
                    start: Vec3([0.0, 0.0, 0.0]),
                    end: Vec3([100.0, 0.0, 0.0]),
                    bounds: Bounds::default(),
                    mask: 1,
                    capsule: false,
                },
                pose,
                rules,
                &mut scratch,
            )
            .unwrap();
        let _ = space.contents_at(Vec3([110.0, 0.0, 0.0]), 0).unwrap();
        let _ = space
            .contents_at_pose(Vec3([50.0, 0.0, 0.0]), 1, pose)
            .unwrap();
        let _ = space.point_leaf(Vec3([10.0, 0.0, 0.0]));
        let _ = space.leaves_in_box(player_box, &mut leaves);
    }
    let after = ALLOCS.get();
    assert_eq!(
        after - before,
        0,
        "steady-state collision queries must not allocate"
    );
}
