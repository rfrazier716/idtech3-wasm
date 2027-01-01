//! Steady-state stepping and submission allocate nothing once pools
//! and scratch are reserved. A thread-local counting allocator (the
//! world-entities precedent) pins it in this test binary only. The
//! scene here counts polygons without storing them, so the fixture
//! itself never allocates (a recording scene's per-poly vertex copy
//! would).

mod common;

use common::PlaneWorld;
use contracts::{GameFault, PointLight, SceneEntity, SceneView};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use vfx::{
    Billboard, BounceParams, DepthOrder, EffectPool, FragmentMotion, MarkPoly, MarkPool,
    RibbonPoint, RibbonTrail, Scene, SceneVertex, ShaderHandle, Trajectory, TrajectoryKind,
    emit_billboard, emit_ribbon, step_fragment,
};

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

/// A scene that only counts, never stores.
#[derive(Default)]
struct CountingScene {
    polys: usize,
    verts: usize,
}

impl Scene for CountingScene {
    fn clear(&mut self) {}
    fn add_entity(&mut self, _entity: &SceneEntity) {}
    fn add_poly(&mut self, _shader: ShaderHandle, verts: &[SceneVertex]) {
        self.polys += 1;
        self.verts += verts.len();
    }
    fn add_light(&mut self, _origin: vfx::Vec3, _radius: f32, _color: vfx::Vec3, _additive: bool) {}
    fn render(&mut self, _view: &SceneView) -> Result<(), GameFault> {
        Ok(())
    }
    fn light_for_point(&mut self, _point: vfx::Vec3) -> Option<PointLight> {
        None
    }
    fn in_pvs(&mut self, _a: vfx::Vec3, _b: vfx::Vec3) -> bool {
        true
    }
}

#[test]
fn steady_state_allocates_nothing() {
    let mut pool: EffectPool<i32> = EffectPool::with_capacity(64);
    let mut marks = MarkPool::with_capacity(64);
    let mut trail = RibbonTrail::with_capacity(32);
    let mut order = DepthOrder::with_capacity(64);
    let mut scene = CountingScene::default();
    let mut world = PlaneWorld::floor(0.0);
    world.traces.reserve(4096);
    let view_axis: [vfx::Vec3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let billboard = Billboard {
        origin: [10.0, 0.0, 50.0],
        half_width: 8.0,
        half_height: 8.0,
        rotation_deg: 25.0,
        rgba: [255; 4],
    };
    let ribbon_points: Vec<RibbonPoint> = (0..8)
        .map(|i| RibbonPoint {
            origin: [i as f32 * 20.0, 0.0, 50.0],
            half_width: 2.0,
            rgba: [255; 4],
            u: i as f32 * 0.1,
        })
        .collect();
    let mark_verts = [SceneVertex {
        xyz: [0.0; 3],
        st: [0.0; 2],
        modulate: [255; 4],
    }; 4];

    let run = |pool: &mut EffectPool<i32>,
               marks: &mut MarkPool,
               trail: &mut RibbonTrail,
               order: &mut DepthOrder,
               scene: &mut CountingScene,
               world: &mut PlaneWorld,
               now: i32| {
        pool.spawn(now);
        pool.step(|item, spawner| {
            if *item % 7 == 0 {
                spawner.spawn(*item + 1);
            }
            *item > now - 1000
        });
        let mut frag = FragmentMotion {
            pos: Trajectory {
                kind: TrajectoryKind::Gravity {
                    accel: [0.0, 0.0, -800.0],
                },
                time_ms: now,
                duration_ms: 0,
                base: [0.0, 0.0, 100.0],
                delta: [10.0, 0.0, 0.0],
            },
            bounce_factor: 0.5,
        };
        let drawn = frag.pos.base;
        let _ = step_fragment(
            &mut frag,
            drawn,
            now + 16,
            16,
            &BounceParams::STOCK,
            &mut |s, e| Ok::<_, ()>(world.trace(s, e)),
        );
        order.sort_back_to_front(
            (0..64).map(|i| [i as f32, 0.0, 0.0]),
            [0.0; 3],
            [1.0, 0.0, 0.0],
        );
        let _ = order.indices().count();
        emit_billboard(scene, ShaderHandle(1), &billboard, &view_axis);
        emit_ribbon(scene, ShaderHandle(2), &ribbon_points, [-100.0, 0.0, 50.0]);
        trail.push(
            now,
            RibbonPoint {
                origin: [now as f32, 0.0, 50.0],
                half_width: 2.0,
                rgba: [255; 4],
                u: 0.0,
            },
        );
        trail.expire(now, 500);
        trail.emit(scene, ShaderHandle(3), [-100.0, 0.0, 50.0]);
        marks.add(MarkPoly::new(
            ShaderHandle(4),
            now,
            4000,
            1000,
            true,
            [1.0; 4],
            &mark_verts,
        ));
        marks.submit(now, scene);
    };

    // Warmup: every buffer reaches steady-state capacity.
    for frame in 0..20 {
        run(
            &mut pool,
            &mut marks,
            &mut trail,
            &mut order,
            &mut scene,
            &mut world,
            frame * 16,
        );
    }
    world.traces.clear();
    ALLOCS.set(0);
    for frame in 20..40 {
        run(
            &mut pool,
            &mut marks,
            &mut trail,
            &mut order,
            &mut scene,
            &mut world,
            frame * 16,
        );
    }
    assert_eq!(ALLOCS.get(), 0, "steady-state vfx work allocated");
    assert!(scene.polys > 0);
}
