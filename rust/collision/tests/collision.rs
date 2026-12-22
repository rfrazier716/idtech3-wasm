//! Unit tests for BSP collision queries, quirks, and error handling.
use collision::{
    AreaError, BOX, Bounds, CAPSULE, CONTENTS_BODY, HandleError, LoadError, Rules, Scratch, Space,
    Sweep, Vec3,
};
use formats::bsp::Lump;

type ModelRow = ([f32; 3], [f32; 3], i32, i32, i32, i32);

/// Minimal synthetic BSP builder for native tests (no game assets needed).
struct BspBuilder {
    entities: Vec<u8>,
    shaders: Vec<(i32, i32)>,
    planes: Vec<([f32; 3], f32)>,
    nodes: Vec<(i32, [i32; 2])>,
    leaves: Vec<(i32, i32, i32, i32, i32, i32)>,
    leaf_surfaces: Vec<i32>,
    leaf_brushes: Vec<i32>,
    models: Vec<ModelRow>,
    brushes: Vec<(i32, i32, i32)>,
    brush_sides: Vec<(i32, i32)>,
    vertices: Vec<[f32; 3]>,
    surfaces: Vec<(i32, i32, i32, [i32; 2])>,
    visibility: Vec<u8>,
}

impl BspBuilder {
    fn new() -> Self {
        Self {
            entities: b"{\"classname\" \"worldspawn\"}\n\0".to_vec(),
            shaders: vec![(0x10, 1)], // surface_flags = 0x10, contents = CONTENTS_SOLID (1)
            planes: Vec::new(),
            nodes: Vec::new(),
            leaves: Vec::new(),
            leaf_surfaces: Vec::new(),
            leaf_brushes: Vec::new(),
            models: Vec::new(),
            brushes: Vec::new(),
            brush_sides: Vec::new(),
            vertices: Vec::new(),
            surfaces: Vec::new(),
            visibility: Vec::new(),
        }
    }

    fn add_plane(&mut self, normal: [f32; 3], dist: f32) -> i32 {
        let idx = self.planes.len() as i32;
        self.planes.push((normal, dist));
        idx
    }

    fn add_box_brush(&mut self, mins: [f32; 3], maxs: [f32; 3], shader: i32) -> i32 {
        let first_side = self.brush_sides.len() as i32;
        let p0 = self.add_plane([-1.0, 0.0, 0.0], -mins[0]);
        let p1 = self.add_plane([1.0, 0.0, 0.0], maxs[0]);
        let p2 = self.add_plane([0.0, -1.0, 0.0], -mins[1]);
        let p3 = self.add_plane([0.0, 1.0, 0.0], maxs[1]);
        let p4 = self.add_plane([0.0, 0.0, -1.0], -mins[2]);
        let p5 = self.add_plane([0.0, 0.0, 1.0], maxs[2]);
        for p in [p0, p1, p2, p3, p4, p5] {
            self.brush_sides.push((p, shader));
        }
        let idx = self.brushes.len() as i32;
        self.brushes.push((first_side, 6, shader));
        idx
    }

    fn add_patch_3x3(&mut self, pts: [[f32; 3]; 9], shader: i32) -> i32 {
        let first_vert = self.vertices.len() as i32;
        self.vertices.extend_from_slice(&pts);
        let idx = self.surfaces.len() as i32;
        self.surfaces.push((shader, 2, first_vert, [3, 3]));
        idx
    }

    fn build(&self) -> Vec<u8> {
        let mut lumps: [Vec<u8>; 17] = core::array::from_fn(|_| Vec::new());

        lumps[0] = self.entities.clone();

        for &(sf, cf) in &self.shaders {
            lumps[1].extend_from_slice(&[0u8; 64]);
            lumps[1].extend_from_slice(&sf.to_le_bytes());
            lumps[1].extend_from_slice(&cf.to_le_bytes());
        }

        for &(n, d) in &self.planes {
            for c in n {
                lumps[2].extend_from_slice(&c.to_le_bytes());
            }
            lumps[2].extend_from_slice(&d.to_le_bytes());
        }

        for &(plane, children) in &self.nodes {
            lumps[3].extend_from_slice(&plane.to_le_bytes());
            lumps[3].extend_from_slice(&children[0].to_le_bytes());
            lumps[3].extend_from_slice(&children[1].to_le_bytes());
            lumps[3].extend_from_slice(&[0u8; 24]);
        }

        for &(cluster, area, fs, ns, fb, nb) in &self.leaves {
            lumps[4].extend_from_slice(&cluster.to_le_bytes());
            lumps[4].extend_from_slice(&area.to_le_bytes());
            lumps[4].extend_from_slice(&[0u8; 24]);
            lumps[4].extend_from_slice(&fs.to_le_bytes());
            lumps[4].extend_from_slice(&ns.to_le_bytes());
            lumps[4].extend_from_slice(&fb.to_le_bytes());
            lumps[4].extend_from_slice(&nb.to_le_bytes());
        }

        for &s in &self.leaf_surfaces {
            lumps[5].extend_from_slice(&s.to_le_bytes());
        }
        for &b in &self.leaf_brushes {
            lumps[6].extend_from_slice(&b.to_le_bytes());
        }

        for &(mins, maxs, fs, ns, fb, nb) in &self.models {
            for c in mins {
                lumps[7].extend_from_slice(&c.to_le_bytes());
            }
            for c in maxs {
                lumps[7].extend_from_slice(&c.to_le_bytes());
            }
            lumps[7].extend_from_slice(&fs.to_le_bytes());
            lumps[7].extend_from_slice(&ns.to_le_bytes());
            lumps[7].extend_from_slice(&fb.to_le_bytes());
            lumps[7].extend_from_slice(&nb.to_le_bytes());
        }

        for &(first, count, shader) in &self.brushes {
            lumps[8].extend_from_slice(&first.to_le_bytes());
            lumps[8].extend_from_slice(&count.to_le_bytes());
            lumps[8].extend_from_slice(&shader.to_le_bytes());
        }

        for &(plane, shader) in &self.brush_sides {
            lumps[9].extend_from_slice(&plane.to_le_bytes());
            lumps[9].extend_from_slice(&shader.to_le_bytes());
        }

        for &xyz in &self.vertices {
            for c in xyz {
                lumps[10].extend_from_slice(&c.to_le_bytes());
            }
            lumps[10].extend_from_slice(&[0u8; 32]);
        }

        for &(shader, kind, first_vert, patch_size) in &self.surfaces {
            lumps[13].extend_from_slice(&shader.to_le_bytes());
            lumps[13].extend_from_slice(&(-1_i32).to_le_bytes());
            lumps[13].extend_from_slice(&kind.to_le_bytes());
            lumps[13].extend_from_slice(&first_vert.to_le_bytes());
            lumps[13].extend_from_slice(&[0u8; 80]);
            lumps[13].extend_from_slice(&patch_size[0].to_le_bytes());
            lumps[13].extend_from_slice(&patch_size[1].to_le_bytes());
        }

        lumps[16] = self.visibility.clone();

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
}

fn sample_map() -> Vec<u8> {
    let mut b = BspBuilder::new();
    let split = b.add_plane([1.0, 0.0, 0.0], 0.0);
    let wall = b.add_box_brush([100.0, -64.0, -64.0], [132.0, 64.0, 64.0], 0);
    let sub_box = b.add_box_brush([-16.0, -16.0, -16.0], [16.0, 16.0, 16.0], 0);
    let patch = b.add_patch_3x3(
        [
            [-64.0, -64.0, 0.0],
            [0.0, -64.0, 32.0],
            [64.0, -64.0, 0.0],
            [-64.0, 0.0, 0.0],
            [0.0, 0.0, 32.0],
            [64.0, 0.0, 0.0],
            [-64.0, 64.0, 0.0],
            [0.0, 64.0, 32.0],
            [64.0, 64.0, 0.0],
        ],
        0,
    );

    b.leaf_brushes.push(wall);
    b.leaf_surfaces.push(patch);

    // Leaf 0 (x >= 0): area 0, cluster 0, contains wall + patch
    b.leaves.push((0, 0, 0, 1, 0, 1));
    // Leaf 1 (x < 0): area 1, cluster 1, contains patch
    b.leaves.push((1, 1, 0, 1, 0, 0));
    b.nodes.push((split, [-1, -2]));

    // Submodel 0 = world, Submodel 1 = sub_box
    b.models
        .push(([-256.0, -256.0, -256.0], [256.0, 256.0, 256.0], 0, 0, 0, 0));
    b.models
        .push(([-16.0, -16.0, -16.0], [16.0, 16.0, 16.0], 0, 0, sub_box, 1));

    // 2 clusters, 4 bytes per row: cluster 0 sees only cluster 0; cluster 1 sees both.
    b.visibility.extend_from_slice(&2_i32.to_le_bytes());
    b.visibility.extend_from_slice(&4_i32.to_le_bytes());
    b.visibility.extend_from_slice(&[0b01, 0, 0, 0]);
    b.visibility.extend_from_slice(&[0b11, 0, 0, 0]);

    b.build()
}

#[test]
fn handles_areas_pvs_and_quirks() {
    let bytes = sample_map();
    let mut space = Space::new();
    let mut scratch = Scratch::new();
    space.load(&bytes, &mut scratch).unwrap();

    // Submodel bounds expanded by +/- 1.0
    let b1 = space.bounds_of(1).unwrap();
    assert_eq!(b1.mins, Vec3([-17.0, -17.0, -17.0]));
    assert_eq!(b1.maxs, Vec3([17.0, 17.0, 17.0]));

    // CAPSULE handle (254) is rejected when submodel_count <= 254 (C quirk)
    assert_eq!(
        space.bounds_of(CAPSULE),
        Err(HandleError::MissingSubModel {
            num_submodels: 2,
            handle: CAPSULE
        })
    );
    assert_eq!(space.bounds_of(-3), Err(HandleError::Negative(-3)));
    assert_eq!(space.bounds_of(300), Err(HandleError::AboveMax(556)));

    // Temp box negative face plane types are 3, 4, 5
    space.set_temp_box(
        Bounds {
            mins: Vec3([-10.0; 3]),
            maxs: Vec3([10.0; 3]),
        },
        false,
    );
    let hit_neg_y = space
        .sweep(
            BOX,
            Sweep {
                start: Vec3([0.0, -50.0, 0.0]),
                end: Vec3([0.0, 0.0, 0.0]),
                bounds: Bounds::default(),
                mask: CONTENTS_BODY,
                capsule: false,
            },
            Rules::default(),
            &mut scratch,
        )
        .unwrap();
    assert_eq!(hit_neg_y.trace.plane.plane_type, 4);
    assert_eq!(hit_neg_y.trace.plane.sign_mask, 2);

    // Areas start disconnected; opening a portal connects them; double close errors
    assert_eq!(space.are_areas_joined(0, 1, false), Ok(false));
    assert_eq!(space.are_areas_joined(-1, 99, true), Ok(true)); // cm_noAreas wins
    space.set_area_portal(0, 1, true).unwrap();
    assert_eq!(space.are_areas_joined(0, 1, false), Ok(true));
    space.set_area_portal(0, 1, false).unwrap();
    assert_eq!(space.are_areas_joined(0, 1, false), Ok(false));
    assert_eq!(
        space.set_area_portal(0, 1, false),
        Err(AreaError::NegativePortalCount)
    );

    // PVS rows
    assert_eq!(space.cluster_count(), 2);
    assert_eq!(space.pvs_row(0).unwrap()[0], 0b01);
    assert_eq!(space.pvs_row(1).unwrap()[0], 0b11);
    assert_eq!(space.pvs_row(-1).unwrap()[0], 0b01);

    // Zero-length point trace still runs position test in patch (is_point stays false)
    let hit_patch = space
        .sweep(
            0,
            Sweep {
                start: Vec3([0.0, 0.0, 100.0]),
                end: Vec3([0.0, 0.0, -100.0]),
                bounds: Bounds::default(),
                mask: 1,
                capsule: false,
            },
            Rules::default(),
            &mut scratch,
        )
        .unwrap();
    assert!(hit_patch.trace.fraction < 1.0);
    assert!(hit_patch.debug_hit.is_some());

    // cm_playerCurveClip = 0 skips swept point trace against patches
    let skip_patch = space
        .sweep(
            0,
            Sweep {
                start: Vec3([0.0, 0.0, 100.0]),
                end: Vec3([0.0, 0.0, -100.0]),
                bounds: Bounds::default(),
                mask: 1,
                capsule: false,
            },
            Rules {
                no_curves: false,
                point_curve_clip: false,
                record_debug: true,
            },
            &mut scratch,
        )
        .unwrap();
    assert_eq!(skip_patch.trace.fraction, 1.0);
}

#[test]
fn rejects_malformed_bsp() {
    let mut space = Space::new();
    let mut scratch = Scratch::new();
    assert!(matches!(
        space.load(&[0u8; 10], &mut scratch),
        Err(LoadError::Format(_))
    ));

    let mut bad_ver = sample_map();
    bad_ver[4..8].copy_from_slice(&45_i32.to_le_bytes());
    assert!(matches!(
        space.load(&bad_ver, &mut scratch),
        Err(LoadError::Format(formats::bsp::Error::Version(45)))
    ));

    let mut no_shaders = BspBuilder::new();
    no_shaders.shaders.clear();
    assert_eq!(
        space.load(&no_shaders.build(), &mut scratch),
        Err(LoadError::EmptyLump(Lump::Shaders))
    );
}

#[test]
fn square_roots_equal_those_of_the_hardware() {
    for bits in (1..0x7f80_0000_u32)
        .step_by(9973)
        .chain([1, 0x7f7f_ffff, 0x3f80_0000])
    {
        let value = f32::from_bits(bits);
        assert_eq!(
            collision::square_root(value).to_bits(),
            value.sqrt().to_bits(),
            "{value}"
        );
    }
}
