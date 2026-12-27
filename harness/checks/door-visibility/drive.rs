//! Door visibility, Rust arm: render::world::Map called
//! natively (select and select_door), with driver.c case
//! generation and the tr_world_rust.c glue around the crate
//! made as the C glue made it. Faults 1-15 are faults.c, in
//! the door entry point they sat in; fault 16 is stub.c, a
//! library that sees nothing.
//!
//! argv: fault views map...
#![allow(dead_code)]
use std::io::Write;

use render::world::{
    ClusterNote, Drawn, Fabric, Facing, Glow, Leaf, Map, Placement, Purpose, Reach, Shade, Sight,
    Sightlines, Split, Surface, Switches, View,
};
use render::Plane;

const STUB: i32 = 16;
const MAX_DLIGHTS: usize = 32;
const MAX_DRAWN_PSHADOWS: usize = 16;

#[derive(Clone, Copy)]
struct Lamp { origin: V3, radius: f32 }
#[derive(Clone, Copy)]
struct Shadow { view_origin: V3, view_radius: f32, light_origin: V3, light_radius: f32, plane: Plane }

struct World {
    map: Map,
    lines: Sightlines,
    doors: Vec<Drawn>,
    surfaces: Vec<Surf>,
    sorted_index: Vec<i32>,
    num_world: usize,
    stamps: Vec<i32>,
    owner_of: Vec<u32>,
    bits: Vec<[u32; 2]>,
    leaves: Vec<formats::bsp::LeafInfo>,
    root_mins: [i32; 3],
    root_maxs: [i32; 3],
    num_nodes: usize,
    num_clusters: i32,
}

struct Drive {
    fault: i32,
    rng: Rng,
    places: [V3; 8],
    areamask: [u8; 32],
    lockpvs: bool,
    showcluster: i32,
    showcluster_modified: bool,
    view_count: i32,
    shifted_entity_num: u32,
    out: std::io::BufWriter<std::io::Stdout>,
}
impl Drive {
    fn print(&mut self, text: &str) {
        self.out.write_all(text.as_bytes()).unwrap();
    }
    fn somewhere(&mut self, world: &World) -> V3 {
        let leaf = &world.leaves[self.rng.random(world.leaves.len() as u32) as usize];
        let mut point = [0.0; 3];
        for i in 0..3 {
            point[i] = if self.rng.random(10) != 0 && leaf.cluster >= 0 {
                self.rng.between(leaf.mins[i] as f32, leaf.maxs[i] as f32)
            } else {
                self.rng.between(world.root_mins[i] as f32 - 500.0,
                                 world.root_maxs[i] as f32 + 500.0)
            };
        }
        point
    }
    fn view(&mut self, world: &mut World, number: i32) {
        let place = self.rng.random(8) as usize;
        if self.rng.random(2) != 0 {
            self.places[place] = self.somewhere(world);
        }
        let origin = self.places[place];
        let axis0 = direction(&mut self.rng);
        let axis2 = perpendicular(axis0);
        let axis1 = cross(axis2, axis0);
        let axis = [axis0, axis1, axis2];
        let mut pvs_origin = origin;
        if self.rng.random(8) == 0 {
            pvs_origin = self.somewhere(world);
        }
        let mode = self.rng.random(10);
        let mut flags = 0u32;
        if mode == 0 { flags |= 0x04; }
        if mode == 1 { flags |= 0x02; }
        if mode == 2 { flags |= 0x04 | 0x02; }
        let mut frustum = [Plane { normal: [0.0; 3], dist: 0.0 }; 5];
        if self.rng.random(8) == 0 {
            let side = self.rng.between(64.0, 2048.0);
            flags |= 0x10;
            for i in 0..4 {
                let sign = if i & 1 != 0 { -1.0 } else { 1.0 };
                frustum[i].normal = scale(axis[1 + i / 2], sign);
                frustum[i].dist = dot(origin, frustum[i].normal) - side;
            }
            frustum[4].normal = scale(axis[0], -1.0);
            let far = self.rng.between(100.0, 8000.0);
            frustum[4].dist = dot(origin, frustum[4].normal) - far;
            if self.rng.random(2) != 0 { flags |= 0x40; }
        } else {
            let fov = self.rng.between(30.0, 150.0);
            let tan = |degrees: f32| ((degrees as f64 * std::f64::consts::PI) / 180.0).tan();
            let xmin = (-4.0 * tan(fov / 2.0)) as f32;
            let xmax = (4.0 * tan(fov / 2.0)) as f32;
            let ymax = (4.0 * tan(fov * 0.75 / 2.0)) as f32;
            let z_far = if self.rng.random(3) != 0 {
                self.rng.between(200.0, 6000.0)
            } else { 0.0 };
            let stereo = if self.rng.random(20) == 0 {
                self.rng.between(-8.0, 8.0)
            } else { 0.0 };
            setup_frustum(origin, axis, xmin, xmax, ymax, 4.0, z_far, stereo,
                          &mut frustum, &mut flags);
        }
        self.view_count += 1;
        let areas_changed = if self.rng.random(6) == 0 {
            for i in 0..32 {
                self.areamask[i] = if self.rng.random(3) != 0 {
                    0
                } else {
                    self.rng.random(256) as u8
                };
            }
            true
        } else {
            self.rng.random(20) == 0
        };
        let no_world = self.rng.random(40) == 0;
        let mut num_lamps = if self.rng.random(3) != 0 {
            self.rng.random(5)
        } else {
            self.rng.random(MAX_DLIGHTS as u32 + 4)
        } as usize;
        let mut lamps: Vec<Lamp> = Vec::new();
        for _ in 0..num_lamps {
            let reach = if self.rng.random(4) != 0 {
                self.rng.between(0.0, 600.0)
            } else {
                self.rng.between(0.0, 4000.0)
            };
            let mut lamp = Lamp { origin: [0.0; 3], radius: 0.0 };
            for j in 0..3 {
                lamp.origin[j] = origin[j] + self.rng.between(-reach, reach);
            }
            lamp.radius = if self.rng.random(10) != 0 {
                self.rng.between(10.0, 400.0)
            } else { 0.0 };
            lamps.push(lamp);
        }
        let mut num_shades = if self.rng.random(3) != 0 {
            self.rng.random(4)
        } else {
            self.rng.random(MAX_DRAWN_PSHADOWS as u32 + 4)
        } as usize;
        let mut shades: Vec<Shadow> = Vec::new();
        for _ in 0..num_shades {
            let mut shadow = Shadow {
                view_origin: [0.0; 3], view_radius: 0.0,
                light_origin: [0.0; 3], light_radius: 0.0,
                plane: Plane { normal: [0.0; 3], dist: 0.0 },
            };
            for j in 0..3 {
                shadow.view_origin[j] = origin[j] + self.rng.between(-500.0, 500.0);
            }
            shadow.view_radius = self.rng.between(5.0, 80.0);
            shadow.light_origin = shadow.view_origin;
            shadow.light_origin[2] += self.rng.between(0.0, 300.0);
            shadow.light_radius = self.rng.between(50.0, 900.0);
            shadow.plane.normal = direction(&mut self.rng);
            shadow.plane.dist = dot(shadow.view_origin, shadow.plane.normal);
            shades.push(shadow);
        }
        let drawworld = self.rng.random(30) != 0;
        let nocull = self.rng.random(15) == 0;
        let nocurves = self.rng.random(10) == 0;
        let face_cull = self.rng.random(5) != 0;
        if self.rng.random(12) == 0 { self.lockpvs = !self.lockpvs; }
        if self.rng.random(10) == 0 {
            self.showcluster ^= 1;
            self.showcluster_modified = true;
        }
        // The scene as the shim fills the view.
        let purpose = if flags & 0x04 != 0 {
            Purpose::Depth
        } else if flags & 0x02 != 0 {
            Purpose::LampShadow
        } else {
            Purpose::Picture
        };
        let switches = Switches {
            no_cull: nocull,
            no_curves: nocurves,
            face_cull,
            lock_pvs: self.lockpvs,
            show_cluster: self.showcluster != 0,
            show_cluster_changed: self.showcluster_modified,
        };
        let mut drawn_list: Vec<(u32, u32)> = Vec::new(); // surface, sort
        let mut leaves_seen = 0u32;
        let mut glowing = 0i32;
        let mut dark = 0i32;
        let mut dlight_mask = 0x5a5a5a5au32;
        let mut vis_bounds = [[12345.0; 3], [-12345.0; 3]];
        let mut notes = String::new();
        let mut entity_num = 77i32;
        // R_AddWorldSurfaces
        if drawworld && !no_world {
            entity_num = 1023;
            self.shifted_entity_num = 1023 << 7;
            num_lamps = num_lamps.min(MAX_DLIGHTS);
            num_shades = num_shades.min(MAX_DRAWN_PSHADOWS);
            let glows: Vec<Glow> = lamps[..num_lamps].iter()
                .map(|l| Glow { at: l.origin, radius: l.radius }).collect();
            let shade_list: Vec<Shade> = shades[..num_shades].iter().map(|s| Shade {
                light: s.light_origin, light_radius: s.light_radius,
                around: s.view_origin, around_radius: s.view_radius, behind: s.plane,
            }).collect();
            let view = View {
                pvs_origin, eye: origin, forward: axis[0], frustum,
                far_plane: flags & 0x40 != 0,
                orthographic: flags & 0x10 != 0,
                purpose, closed_areas: self.areamask, areas_changed,
                glows: &glows, shades: &shade_list,
            };
            let (bounds, dark_glows, leaves, note, taken) = if self.fault == STUB {
                ([[99999.0; 3], [-99999.0; 3]], !0u32, 0, None, false)
            } else {
                let found = world.map.select(&mut world.lines, &view, &switches);
                (found.bounds, found.dark_glows, found.leaves_seen, found.note,
                 found.show_cluster_taken)
            };
            match note {
                Some(ClusterNote::Back { cluster, area, set }) => {
                    notes = format!("found cluster:{}  area:{}  index:{}\n", cluster, area, set);
                }
                Some(ClusterNote::Entered { cluster, area }) => {
                    notes = format!("cluster:{}  area:{}\n", cluster, area);
                }
                None => {}
            }
            if taken { self.showcluster_modified = false; }
            leaves_seen += leaves;
            vis_bounds = bounds;
            if self.fault != STUB {
                for &beyond in &world.lines.beyond().to_vec() {
                    world.stamps[beyond as usize] = self.view_count;
                }
                for drawn in &world.lines.drawn().to_vec() {
                    let surface = drawn.surface as usize;
                    if matches!(world.surfaces[surface].kind,
                                Kind::Face | Kind::Grid | Kind::Triangles) {
                        world.bits[surface] = [drawn.glows, drawn.shades];
                    }
                    if drawn.glows != 0 { glowing += 1; } else { dark += 1; }
                    drawn_list.push((drawn.surface, self.sort(world, surface,
                                                              drawn.glows != 0,
                                                              drawn.shades != 0)));
                }
            }
            dlight_mask = dark_glows;
        }
        let hash = self.hash_drawn(world, &drawn_list);
        self.print(&format!("view {} world {} flags {:x} lamps {} shades {} drawn {} {:016x}",
                            number, drawworld as i32, flags, num_lamps, num_shades,
                            drawn_list.len(), hash));
        let beyond_hash = self.hash_stamped(world);
        self.print(&format!(" beyond {:016x}", beyond_hash));
        // A door or platform.
        let extra = world.surfaces.len() - world.num_world;
        if extra > 0 && drawworld && self.rng.random(4) != 0 {
            num_lamps = num_lamps.min(MAX_DLIGHTS);
            let first = world.num_world + self.rng.random(extra as u32) as usize;
            let count = 1 + self.rng.random((world.surfaces.len() - first) as u32) as usize;
            let mut bounds = [[0.0; 3]; 2];
            for i in 0..3 {
                bounds[0][i] = self.rng.between(-3000.0, 3000.0);
                bounds[1][i] = bounds[0][i] + self.rng.between(0.0, 3000.0);
            }
            if self.rng.random(2) != 0 {
                bounds = [[-100000.0; 3], [100000.0; 3]];
            }
            let mut door_origin = self.somewhere(world);
            let door_axis0 = direction(&mut self.rng);
            let door_axis2 = perpendicular(door_axis0);
            let door_axis1 = cross(door_axis2, door_axis0);
            let mut door_axis = [door_axis0, door_axis1, door_axis2];
            if self.rng.random(3) == 0 {
                door_axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            }
            if self.rng.random(2) != 0 {
                door_axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
                for i in 0..3 {
                    door_origin[i] = self.rng.between(-60.0, 60.0);
                }
            }
            let delta = sub(origin, door_origin);
            let eye = [dot(delta, door_axis[0]), dot(delta, door_axis[1]),
                       dot(delta, door_axis[2])];
            let need_dlights = self.rng.random(4) != 0 && num_lamps > 0;
            entity_num = 5;
            for i in first..first + count {
                if self.rng.random(2) != 0 {
                    world.stamps[i] = self.view_count;
                }
            }
            if self.rng.random(2) != 0 && num_lamps > 0 {
                let any = &world.surfaces[first];
                let at = if any.cull_type & 2 != 0 { any.center } else { any.bounds[0] };
                lamps[0].origin = add(at, door_origin);
                lamps[0].radius = self.rng.between(50.0, 600.0);
            }
            let before = drawn_list.len();
            let glowing_before = glowing;
            let dark_before = dark;
            // R_AddBrushModelSurfaces
            let planes = if flags & 0x40 != 0 { 5 } else { 4 };
            let frustum_cull = render::Frustum { planes: &frustum[..planes], no_cull: nocull };
            let pose = render::Pose { origin: door_origin, axis: door_axis };
            if frustum_cull.local_box(&pose, bounds) != render::Cull::Out {
                let mut list: Vec<u32> = Vec::new();
                for i in first..first + count {
                    if world.stamps[i] != self.view_count {
                        world.stamps[i] = self.view_count;
                        list.push(i as u32);
                    }
                }
                let glows: Vec<Glow> = lamps[..num_lamps].iter()
                    .map(|l| Glow { at: l.origin, radius: l.radius }).collect();
                let mut view = View {
                    pvs_origin, eye, forward: axis[0], frustum,
                    far_plane: flags & 0x40 != 0,
                    orthographic: flags & 0x10 != 0,
                    purpose, closed_areas: self.areamask, areas_changed,
                    glows: &glows, shades: &[],
                };
                let mut switches = switches;
                let mut place = Placement { origin: door_origin, axis: door_axis, eye };
                let mut lit = need_dlights;
                let mut glow_count = num_lamps;
                match self.fault {
                    1 => place.eye = view.eye,
                    2 => place.axis = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    3 => place.origin = [0.0; 3],
                    4 => lit = true,
                    5 => switches.face_cull = !switches.face_cull,
                    6 => view.far_plane = !view.far_plane,
                    7 => switches.no_cull = !switches.no_cull,
                    8 => switches.no_curves = !switches.no_curves,
                    9 => view.orthographic = !view.orthographic,
                    10 => view.purpose = if view.purpose == Purpose::Picture {
                        Purpose::Depth
                    } else {
                        Purpose::Picture
                    },
                    11 if glow_count > 0 => glow_count -= 1,
                    _ => {}
                }
                view.glows = &glows[..glow_count];
                let mut found: Vec<Drawn> = Vec::new();
                if self.fault != STUB {
                    world.map.select_door(&list, &place, &view, &switches, lit,
                                          &mut world.doors);
                    found = world.doors.clone();
                }
                if (12..=15).contains(&self.fault) && !found.is_empty() {
                    match self.fault {
                        12 => { found.pop(); }
                        13 => found[0].surface += 1,
                        14 => found[0].glows ^= 1,
                        15 => {
                            let last = found.len() - 1;
                            found.swap(0, last);
                        }
                        _ => {}
                    }
                }
                for drawn in &found {
                    let surface = drawn.surface as usize;
                    if matches!(world.surfaces[surface].kind,
                                Kind::Face | Kind::Grid | Kind::Triangles) {
                        world.bits[surface] = [drawn.glows, 0];
                    }
                    if drawn.glows != 0 { glowing += 1; } else { dark += 1; }
                    drawn_list.push((drawn.surface, self.sort(world, surface,
                                                              drawn.glows != 0, false)));
                }
            }
            let hash = self.hash_drawn(world, &drawn_list[before..]);
            self.print(&format!(" door {}+{} lit {} drawn {} {:016x} glowing {} dark {}",
                                first, count, need_dlights as i32,
                                drawn_list.len() - before, hash,
                                glowing - glowing_before, dark - dark_before));
            let stamped = self.hash_stamped(world);
            self.print(&format!(" stamped {:016x}", stamped));
        }
        let mut hash = 14695981039346656037u64;
        for bound in &vis_bounds {
            for value in bound {
                hash = (hash ^ value.to_bits() as u64).wrapping_mul(1099511628211);
            }
        }
        self.print(&format!(" bounds {:016x} leaves {} glowing {} dark {} mask {:08x} entity {} showcluster {} {}\n",
                            hash, leaves_seen, glowing, dark, dlight_mask, entity_num,
                            self.showcluster, self.showcluster_modified as i32));
        if !notes.is_empty() {
            self.print(&notes);
        }
    }
    fn sort(&self, world: &World, surface: usize, dlight: bool, pshadow: bool) -> u32 {
        (world.sorted_index[surface] as u32) << 17
            | self.shifted_entity_num
            | (world.surfaces[surface].fog_index as u32) << 2
            | (pshadow as u32) << 1
            | dlight as u32
    }
    fn hash_drawn(&self, world: &World, drawn: &[(u32, u32)]) -> u64 {
        let mut hash = 14695981039346656037u64;
        for &(surface, sort) in drawn {
            let found = world.owner_of.get(surface as usize).copied().unwrap_or(surface);
            let bits = if (found as usize) < world.surfaces.len()
                && matches!(world.surfaces[found as usize].kind,
                            Kind::Face | Kind::Grid | Kind::Triangles) {
                world.bits[found as usize]
            } else {
                [0, 0]
            };
            for word in [found, sort, 0, bits[0], bits[1]] {
                hash = (hash ^ word as u64).wrapping_mul(1099511628211);
            }
        }
        hash
    }
    fn hash_stamped(&self, world: &World) -> u64 {
        let mut hash = 14695981039346656037u64;
        for i in world.num_world..world.surfaces.len() {
            if world.stamps[i] == self.view_count {
                hash = (hash ^ i as u64).wrapping_mul(1099511628211);
            }
        }
        hash
    }
    fn map(&mut self, path: &str, views: i32) {
        let bytes = std::fs::read(path).expect("a map file");
        let map = load_map(&bytes);
        let num_world = map.models[0].surfaces.1 as usize;
        let mut leaf_surfaces = map.leaf_surfaces.clone();
        if map.surfaces.len() > num_world {
            let extra = map.surfaces.len() - num_world;
            let mut i = 0;
            while i < leaf_surfaces.len() {
                leaf_surfaces[i] = (num_world + i % extra) as i32;
                i += 37;
            }
        }
        let splits: Vec<Split> = map.nodes.iter().map(|node| {
            let plane = &map.planes[node.plane as usize];
            Split {
                plane: Plane { normal: plane.normal, dist: plane.dist },
                mins: node.mins.map(|v| v as f32),
                maxs: node.maxs.map(|v| v as f32),
                children: node.children,
            }
        }).collect();
        let leaves: Vec<Leaf> = map.leaves.iter().map(|leaf| Leaf {
            mins: leaf.mins.map(|v| v as f32),
            maxs: leaf.maxs.map(|v| v as f32),
            cluster: leaf.cluster,
            area: leaf.area,
            first_surface: leaf.surfaces.0 as u32,
            surface_count: leaf.surfaces.1 as u32,
        }).collect();
        let mut sorted_index = Vec::new();
        let surfaces: Vec<Surface> = map.surfaces.iter().map(|surface| {
            let name = &map.shaders[surface.shader_num as usize].name;
            let mut h = 5381u32;
            for &c in name {
                h = h.wrapping_mul(33).wrapping_add(c as u32);
            }
            let material = if surface.default_shader { 0 } else { (h % 7) as i32 };
            sorted_index.push(material + 1);
            Surface {
                fabric: match surface.kind {
                    Kind::Face => Fabric::Face,
                    Kind::Grid => Fabric::Curve,
                    Kind::Triangles => Fabric::Soup,
                    Kind::Flare => Fabric::Flare,
                    Kind::Skip => Fabric::Other,
                },
                reach: Reach {
                    plane: (surface.cull_type & 4 != 0)
                        .then(|| {
                            let (normal, dist) = surface.cull_plane.unwrap_or(([0.0; 3], 0.0));
                            Plane { normal, dist }
                        }),
                    bounds: (surface.cull_type & 1 != 0).then_some(surface.bounds),
                    ball: (surface.cull_type & 2 != 0)
                        .then_some((surface.center, surface.radius)),
                },
                facing: match material % 3 {
                    0 => Facing::Front,
                    1 => Facing::Back,
                    _ => Facing::Both,
                },
            }
        }).collect();
        let (clusters, sight) = if map.visibility.len() >= 8 {
            let clusters = i32::from_le_bytes(map.visibility[0..4].try_into().unwrap());
            let cluster_bytes = i32::from_le_bytes(map.visibility[4..8].try_into().unwrap());
            let sight = (cluster_bytes > 0).then(|| Sight {
                row_bytes: cluster_bytes as usize,
                rows: map.visibility[8..].to_vec(),
            });
            (clusters, sight)
        } else {
            (map.leaves.iter().map(|l| l.cluster + 1).max().unwrap_or(0), None)
        };
        let render_map = Map::new(splits, leaves,
                                  leaf_surfaces.iter().map(|&s| s as u32).collect(),
                                  surfaces, num_world, clusters, sight)
            .expect("a map tree");
        let lines = Sightlines::new(&render_map);
        let num_surfaces = map.surfaces.len();
        let num_nodes = map.nodes.len() + map.leaves.len();
        let owner_of = owner_map(&map.surfaces);
        let mut world = World {
            map: render_map, lines, doors: Vec::new(),
            surfaces: map.surfaces, sorted_index, num_world,
            stamps: vec![0; num_surfaces], owner_of,
            bits: vec![[0; 2]; num_surfaces],
            root_mins: map.nodes[0].mins, root_maxs: map.nodes[0].maxs,
            leaves: map.leaves, num_nodes,
            num_clusters: clusters,
        };
        for i in 0..8 {
            self.places[i] = self.somewhere(&world);
        }
        self.print(&format!("map {}: {} surfaces ({} of the world), {} nodes, {} clusters\n",
                            path, num_surfaces, num_world, world.num_nodes, clusters));
        for i in 0..views {
            self.view(&mut world, i);
        }
    }
}
// R_SetupFrustum of tr_main.c.
fn setup_frustum(origin: V3, axis: [V3; 3], xmin: f32, xmax: f32, ymax: f32,
                 z_proj: f32, z_far: f32, stereo: f32,
                 frustum: &mut [Plane; 5], flags: &mut u32) {
    let sqrt = |v: f32| (v as f64).sqrt() as f32;
    let ofsorigin;
    if stereo == 0.0 && xmin == -xmax {
        ofsorigin = origin;
        let length = sqrt(xmax * xmax + z_proj * z_proj);
        let oppleg = xmax / length;
        let adjleg = z_proj / length;
        frustum[0].normal = ma(scale(axis[0], oppleg), adjleg, axis[1]);
        frustum[1].normal = ma(scale(axis[0], oppleg), -adjleg, axis[1]);
    } else {
        ofsorigin = ma(origin, stereo, axis[1]);
        let oppleg = xmax + stereo;
        let length = sqrt(oppleg * oppleg + z_proj * z_proj);
        frustum[0].normal = ma(scale(axis[0], oppleg / length), z_proj / length, axis[1]);
        let oppleg = xmin + stereo;
        let length = sqrt(oppleg * oppleg + z_proj * z_proj);
        frustum[1].normal = ma(scale(axis[0], -oppleg / length), -z_proj / length, axis[1]);
    }
    let length = sqrt(ymax * ymax + z_proj * z_proj);
    let oppleg = ymax / length;
    let adjleg = z_proj / length;
    frustum[2].normal = ma(scale(axis[0], oppleg), adjleg, axis[2]);
    frustum[3].normal = ma(scale(axis[0], oppleg), -adjleg, axis[2]);
    for i in 0..4 {
        frustum[i].dist = dot(ofsorigin, frustum[i].normal);
    }
    if z_far != 0.0 {
        let farpoint = ma(ofsorigin, z_far, axis[0]);
        frustum[4].normal = scale(axis[0], -1.0);
        frustum[4].dist = dot(farpoint, frustum[4].normal);
        *flags |= 0x40;
    }
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fault: i32 = args[1].parse().unwrap();
    let views: i32 = args[2].parse().unwrap();
    let mut drive = Drive {
        fault, rng: Rng(2463534242), places: [[0.0; 3]; 8],
        areamask: [0; 32], lockpvs: false, showcluster: 0,
        showcluster_modified: false, view_count: 0, shifted_entity_num: 0,
        out: std::io::BufWriter::new(std::io::stdout()),
    };
    for path in &args[3..] {
        drive.map(path, views);
    }
    drive.print("done\n");
    drive.out.flush().unwrap();
}

// The driver's SurfaceOf: owners sorted by data pointer with
// qsort, then bsearch. Every SF_SKIP surface shares one static
// data pointer, the lowest of them, so bsearch lands on
// whichever duplicate the sort left in its path. The other
// surfaces' data is allocated in surface order. This is musl's
// smoothsort and bsearch, on (pointer rank, surface) pairs.
fn owner_map(surfaces: &[Surf]) -> Vec<u32> {
    let mut rank = 1u32;
    let mut owners: Vec<(u32, u32)> = surfaces.iter().enumerate().map(|(i, s)| {
        if s.kind == Kind::Skip {
            (0, i as u32)
        } else {
            let key = rank;
            rank += 1;
            (key, i as u32)
        }
    }).collect();
    smoothsort(&mut owners);
    surfaces.iter().enumerate().map(|(i, s)| {
        if s.kind != Kind::Skip {
            return i as u32;
        }
        // bsearch for key 0
        let (mut base, mut nel) = (0usize, owners.len());
        loop {
            let at = base + nel / 2;
            match 0u32.cmp(&owners[at].0) {
                std::cmp::Ordering::Less => nel /= 2,
                std::cmp::Ordering::Greater => {
                    base = at + 1;
                    nel -= nel / 2 + 1;
                }
                std::cmp::Ordering::Equal => return owners[at].1,
            }
        }
    }).collect()
}
fn smoothsort(a: &mut [(u32, u32)]) {
    fn cycle(a: &mut [(u32, u32)], ar: &[usize]) {
        if ar.len() < 2 { return; }
        let tmp = a[ar[0]];
        for i in 0..ar.len() - 1 {
            a[ar[i]] = a[ar[i + 1]];
        }
        a[ar[ar.len() - 1]] = tmp;
    }
    fn sift(a: &mut [(u32, u32)], mut head: usize, mut pshift: i32, lp: &[usize]) {
        let mut ar = vec![head];
        while pshift > 1 {
            let rt = head - 1;
            let lf = head - 1 - lp[(pshift - 2) as usize];
            if a[ar[0]].0 >= a[lf].0 && a[ar[0]].0 >= a[rt].0 { break; }
            if a[lf].0 >= a[rt].0 {
                ar.push(lf);
                head = lf;
                pshift -= 1;
            } else {
                ar.push(rt);
                head = rt;
                pshift -= 2;
            }
        }
        cycle(a, &ar);
    }
    fn pntz(p: [u32; 2]) -> i32 {
        if p[0] != 1 {
            (p[0] - 1).trailing_zeros() as i32
        } else if p[1] != 0 {
            32 + p[1].trailing_zeros() as i32
        } else {
            0
        }
    }
    fn shl(p: &mut [u32; 2], mut n: i32) {
        if n >= 32 {
            n -= 32;
            p[1] = p[0];
            p[0] = 0;
            if n == 0 { return; }
        }
        p[1] = (p[1] << n) | (p[0] >> (32 - n));
        p[0] <<= n;
    }
    fn shr(p: &mut [u32; 2], mut n: i32) {
        if n >= 32 {
            n -= 32;
            p[0] = p[1];
            p[1] = 0;
            if n == 0 { return; }
        }
        p[0] = (p[0] >> n) | (p[1] << (32 - n));
        p[1] >>= n;
    }
    fn trinkle(a: &mut [(u32, u32)], mut head: usize, pp: [u32; 2],
               mut pshift: i32, mut trusty: bool, lp: &[usize]) {
        let mut p = pp;
        let mut ar = vec![head];
        while p[0] != 1 || p[1] != 0 {
            let stepson = head - lp[pshift as usize];
            if a[stepson].0 <= a[ar[0]].0 { break; }
            if !trusty && pshift > 1 {
                let rt = head - 1;
                let lf = head - 1 - lp[(pshift - 2) as usize];
                if a[rt].0 >= a[stepson].0 || a[lf].0 >= a[stepson].0 { break; }
            }
            ar.push(stepson);
            head = stepson;
            let trail = pntz(p);
            shr(&mut p, trail);
            pshift += trail;
            trusty = false;
        }
        if !trusty {
            cycle(a, &ar);
            sift(a, head, pshift, lp);
        }
    }
    let nel = a.len();
    if nel == 0 { return; }
    let mut lp = [0usize; 48];
    lp[0] = 1;
    lp[1] = 1;
    let mut i = 2;
    loop {
        lp[i] = lp[i - 2] + lp[i - 1] + 1;
        if lp[i] >= nel { break; }
        i += 1;
    }
    let mut p = [1u32, 0];
    let mut pshift = 1i32;
    let mut head = 0usize;
    let high = nel - 1;
    while head < high {
        if p[0] & 3 == 3 {
            sift(a, head, pshift, &lp);
            shr(&mut p, 2);
            pshift += 2;
        } else {
            if lp[(pshift - 1) as usize] >= high - head {
                trinkle(a, head, p, pshift, false, &lp);
            } else {
                sift(a, head, pshift, &lp);
            }
            if pshift == 1 {
                shl(&mut p, 1);
                pshift = 0;
            } else {
                shl(&mut p, pshift - 1);
                pshift = 1;
            }
        }
        p[0] |= 1;
        head += 1;
    }
    trinkle(a, head, p, pshift, false, &lp);
    while pshift != 1 || p[0] != 1 || p[1] != 0 {
        if pshift <= 1 {
            let trail = pntz(p);
            shr(&mut p, trail);
            pshift += trail;
        } else {
            shl(&mut p, 2);
            pshift -= 2;
            p[0] ^= 7;
            shr(&mut p, 1);
            trinkle(a, head - lp[pshift as usize] - 1, p, pshift + 1, true, &lp);
            shl(&mut p, 1);
            p[0] |= 1;
            trinkle(a, head - 1, p, pshift, true, &lp);
        }
        head -= 1;
    }
}
// ---- case generation, mirroring driver.c ----
struct Rng(u32);
impl Rng {
    fn random(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 4) % below
    }
    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * (self.random(1 << 20) as f32 / 1048576.0)
    }
}

type V3 = [f32; 3];
fn dot(a: V3, b: V3) -> f32 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] }
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: V3, b: V3) -> V3 { [a[0] - b[0], a[1] - b[1], a[2] - b[2]] }
fn add(a: V3, b: V3) -> V3 { [a[0] + b[0], a[1] + b[1], a[2] + b[2]] }
fn scale(a: V3, s: f32) -> V3 { [a[0] * s, a[1] * s, a[2] * s] }
// VectorMA(v, s, b, o): o[i] = v[i] + b[i] * s
fn ma(v: V3, s: f32, b: V3) -> V3 { [v[0] + b[0] * s, v[1] + b[1] * s, v[2] + b[2] * s] }
fn length(v: V3) -> f32 { (dot(v, v) as f64).sqrt() as f32 }
fn normalize(v: &mut V3) -> f32 {
    let mut len = dot(*v, *v);
    if len != 0.0 {
        let ilength = 1.0 / ((len as f64).sqrt() as f32);
        len *= ilength;
        *v = scale(*v, ilength);
    }
    len
}
fn normalize2(v: V3) -> V3 {
    let len = dot(v, v);
    if len != 0.0 {
        let ilength = 1.0 / ((len as f64).sqrt() as f32);
        scale(v, ilength)
    } else {
        [0.0; 3]
    }
}
fn perpendicular(src: V3) -> V3 {
    let mut pos = 0;
    let mut minelem = 1.0f32;
    for i in 0..3 {
        if src[i].abs() < minelem {
            pos = i;
            minelem = src[i].abs();
        }
    }
    let mut temp = [0.0; 3];
    temp[pos] = 1.0;
    // ProjectPointOnPlane
    let mut inv_denom = dot(src, src);
    inv_denom = 1.0 / inv_denom;
    let d = dot(src, temp) * inv_denom;
    let n = scale(src, inv_denom);
    let mut dst = [temp[0] - d * n[0], temp[1] - d * n[1], temp[2] - d * n[2]];
    normalize(&mut dst);
    dst
}
fn direction(rng: &mut Rng) -> V3 {
    loop {
        let mut out = [rng.between(-1.0, 1.0), rng.between(-1.0, 1.0), rng.between(-1.0, 1.0)];
        if normalize(&mut out) != 0.0 {
            return out;
        }
    }
}

// ---- map loading, mirroring tr_bsp.c as the drivers set it up ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind { Skip, Face, Grid, Triangles, Flare }
#[derive(Clone, Copy)]
struct Vert { xyz: V3, normal: [i16; 3] }
struct Grid {
    width: usize,
    height: usize,
    verts: Vec<Vert>,
    indexes: Vec<u16>,
    width_lod_error: Vec<f32>,
    height_lod_error: Vec<f32>,
    lod_origin: V3,
    lod_radius: f32,
    lod_stitched: bool,
}
struct Surf {
    kind: Kind,
    verts: Vec<Vert>,
    indexes: Vec<u16>,
    cull_plane: Option<(V3, f32)>,
    // cullinfo: type bits 1 box, 2 sphere, 4 plane
    cull_type: i32,
    bounds: [V3; 2],
    center: V3,
    radius: f32,
    fog_index: i32,
    shader_num: i32,
    // ParseFace puts the default shader on a face with too
    // many points.
    default_shader: bool,
    grid: Option<Box<Grid>>,
}
impl Surf {
    fn verts(&self) -> &[Vert] {
        match &self.grid { Some(g) => &g.verts, None => &self.verts }
    }
    fn indexes(&self) -> &[u16] {
        match &self.grid { Some(g) => &g.indexes, None => &self.indexes }
    }
}
fn pack_normal(v: V3) -> [i16; 3] {
    // The drivers' R_VaoPackNormal: truncation.
    [0, 1, 2].map(|i| (v[i] * 32767.0) as i32 as i16)
}
fn unpack_normal(p: [i16; 3]) -> V3 {
    // The drivers' R_VaoUnpackNormal: VectorScale(pack, 1 / 32767.0f).
    [0, 1, 2].map(|i| p[i] as f32 * (1.0 / 32767.0f32))
}
fn clear_bounds() -> [V3; 2] { [[f32::MAX; 3], [f32::MIN; 3]] }
fn add_point(bounds: &mut [V3; 2], p: V3) {
    for i in 0..3 {
        if p[i] < bounds[0][i] { bounds[0][i] = p[i]; }
        if p[i] > bounds[1][i] { bounds[1][i] = p[i]; }
    }
}
fn mesh_indexes(width: usize, height: usize) -> Vec<u16> {
    let mut indexes = Vec::new();
    for i in 0..height - 1 {
        for j in 0..width - 1 {
            let v1 = (i * width + j + 1) as u16;
            let v2 = v1 - 1;
            let v3 = v2 + width as u16;
            let v4 = v3 + 1;
            indexes.extend_from_slice(&[v2, v3, v1, v1, v3, v4]);
        }
    }
    indexes
}
// MakeMeshNormals of tr_curve.c, with the drivers' pack.
fn mesh_normals(width: usize, height: usize, verts: &mut [Vert]) {
    const NEIGHBORS: [(i32, i32); 8] = [(0,1),(1,1),(1,0),(1,-1),(0,-1),(-1,-1),(-1,0),(-1,1)];
    let xyz: Vec<V3> = verts.iter().map(|v| v.xyz).collect();
    let mut wrap_width = true;
    for i in 0..height {
        let delta = sub(xyz[i * width], xyz[i * width + width - 1]);
        if dot(delta, delta) > 1.0 { wrap_width = false; break; }
    }
    let mut wrap_height = true;
    for i in 0..width {
        let delta = sub(xyz[i], xyz[(height - 1) * width + i]);
        if dot(delta, delta) > 1.0 { wrap_height = false; break; }
    }
    for i in 0..width {
        for j in 0..height {
            let base = xyz[j * width + i];
            let mut around = [[0.0; 3]; 8];
            let mut good = [false; 8];
            for k in 0..8 {
                for dist in 1..=3i32 {
                    let mut x = i as i32 + NEIGHBORS[k].0 * dist;
                    let mut y = j as i32 + NEIGHBORS[k].1 * dist;
                    if wrap_width {
                        if x < 0 { x = width as i32 - 1 + x; }
                        else if x >= width as i32 { x = 1 + x - width as i32; }
                    }
                    if wrap_height {
                        if y < 0 { y = height as i32 - 1 + y; }
                        else if y >= height as i32 { y = 1 + y - height as i32; }
                    }
                    if x < 0 || x >= width as i32 || y < 0 || y >= height as i32 { break; }
                    let mut temp = sub(xyz[y as usize * width + x as usize], base);
                    if normalize(&mut temp) < 0.001 { continue; }
                    good[k] = true;
                    around[k] = temp;
                    break;
                }
            }
            let mut sum = [0.0; 3];
            for k in 0..8 {
                if !good[k] || !good[(k + 1) & 7] { continue; }
                let mut normal = cross(around[(k + 1) & 7], around[k]);
                if normalize(&mut normal) < 0.001 { continue; }
                sum = add(normal, sum);
            }
            verts[j * width + i].normal = pack_normal(normalize2(sum));
        }
    }
}
fn grid_from_rows(rows: Vec<Vec<Vert>>, errors: [[f32; render::GRID_MAX]; 2]) -> Grid {
    let height = rows.len();
    let width = rows.first().map_or(0, Vec::len);
    let mut verts: Vec<Vert> = rows.into_iter().flatten().collect();
    mesh_normals(width, height, &mut verts);
    Grid {
        width, height,
        indexes: mesh_indexes(width, height),
        verts,
        width_lod_error: errors[0][..width].to_vec(),
        height_lod_error: errors[1][..height].to_vec(),
        lod_origin: [0.0; 3],
        lod_radius: 0.0,
        lod_stitched: false,
    }
}
fn grid_bounds(g: &Grid) -> ([V3; 2], V3, f32) {
    let mut bounds = clear_bounds();
    for v in &g.verts { add_point(&mut bounds, v.xyz); }
    let center = scale(add(bounds[0], bounds[1]), 0.5);
    let radius = length(sub(bounds[0], center));
    (bounds, center, radius)
}
// R_GridInsertColumn / R_GridInsertRow: the inserted line is the
// average of its neighbours, with one point replaced; normals are
// made again. The lod error stored is never read back into a
// vertex, index or cull answer in these checks.
fn grid_insert_column(g: &mut Grid, column: usize, row: usize, point: V3, loderror: f32) {
    if g.width + 1 > 65 { return; }
    let (width, height) = (g.width + 1, g.height);
    let mut verts = Vec::with_capacity(width * height);
    for j in 0..height {
        for i in 0..width {
            if i == column {
                let a = g.verts[j * g.width + i - 1].xyz;
                let b = g.verts[j * g.width + i].xyz;
                let mut xyz = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])];
                if j == row { xyz = point; }
                verts.push(Vert { xyz, normal: [0; 3] });
            } else {
                let old = if i < column { i } else { i - 1 };
                verts.push(g.verts[j * g.width + old]);
            }
        }
    }
    let mut width_lod_error = Vec::with_capacity(width);
    let mut old = 0;
    for i in 0..width {
        if i == column { width_lod_error.push(loderror); }
        else { width_lod_error.push(g.width_lod_error[old]); old += 1; }
    }
    mesh_normals(width, height, &mut verts);
    g.width = width;
    g.indexes = mesh_indexes(width, height);
    g.verts = verts;
    g.width_lod_error = width_lod_error;
}
fn grid_insert_row(g: &mut Grid, row: usize, column: usize, point: V3, loderror: f32) {
    if g.height + 1 > 65 { return; }
    let (width, height) = (g.width, g.height + 1);
    let mut verts = Vec::with_capacity(width * height);
    for i in 0..height {
        for j in 0..width {
            if i == row {
                let a = g.verts[(i - 1) * width + j].xyz;
                let b = g.verts[i * width + j].xyz;
                let mut xyz = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1]), 0.5 * (a[2] + b[2])];
                if j == column { xyz = point; }
                verts.push(Vert { xyz, normal: [0; 3] });
            } else {
                let old = if i < row { i } else { i - 1 };
                verts.push(g.verts[old * width + j]);
            }
        }
    }
    let mut height_lod_error = Vec::with_capacity(height);
    let mut old = 0;
    for i in 0..height {
        if i == row { height_lod_error.push(loderror); }
        else { height_lod_error.push(g.height_lod_error[old]); old += 1; }
    }
    mesh_normals(width, height, &mut verts);
    g.height = height;
    g.indexes = mesh_indexes(width, height);
    g.verts = verts;
    g.height_lod_error = height_lod_error;
}
fn merged_width_points(g: &Grid, offset: usize) -> bool {
    for i in 1..g.width.saturating_sub(1) {
        for j in i + 1..g.width.saturating_sub(1) {
            let a = g.verts[i + offset].xyz;
            let b = g.verts[j + offset].xyz;
            if (a[0] - b[0]).abs() > 0.1 { continue; }
            if (a[1] - b[1]).abs() > 0.1 { continue; }
            if (a[2] - b[2]).abs() > 0.1 { continue; }
            return true;
        }
    }
    false
}
fn merged_height_points(g: &Grid, offset: usize) -> bool {
    for i in 1..g.height.saturating_sub(1) {
        for j in i + 1..g.height.saturating_sub(1) {
            let a = g.verts[g.width * i + offset].xyz;
            let b = g.verts[g.width * j + offset].xyz;
            if (a[0] - b[0]).abs() > 0.1 { continue; }
            if (a[1] - b[1]).abs() > 0.1 { continue; }
            if (a[2] - b[2]).abs() > 0.1 { continue; }
            return true;
        }
    }
    false
}
fn close(a: V3, b: V3) -> bool {
    (a[0] - b[0]).abs() <= 0.1 && (a[1] - b[1]).abs() <= 0.1 && (a[2] - b[2]).abs() <= 0.1
}
fn same_point(a: V3, b: V3) -> bool {
    (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01 && (a[2] - b[2]).abs() < 0.01
}
// One stitch of R_StitchPatches, in its order: the four edge
// directions of grid1, each forward then backward. Returns true
// when a column or row was inserted into grid2.
fn stitch_patches(surfs: &mut [Surf], g1num: usize, g2num: usize) -> bool {
    // Edges of grid1 as vertex index functions, with the lod
    // error table and merged test of each. The C code repeats
    // the same body eight times; the order is: top edge
    // forward, left/right edges forward, top edge backward,
    // side edges backward (each over both edges of the pair).
    #[derive(Clone, Copy)]
    enum Edge { Width(usize), Height(usize) } // offset kind: 0 first, 1 last
    let (w1, h1) = {
        let g = surfs[g1num].grid.as_ref().unwrap();
        (g.width, g.height)
    };
    let edge_len = |e: Edge| match e { Edge::Width(_) => w1, Edge::Height(_) => h1 };
    let edge_at = |surfs: &[Surf], e: Edge, k: usize| -> V3 {
        let g = surfs[g1num].grid.as_ref().unwrap();
        match e {
            Edge::Width(0) => g.verts[k].xyz,
            Edge::Width(_) => g.verts[(g.height - 1) * g.width + k].xyz,
            Edge::Height(0) => g.verts[g.width * k].xyz,
            Edge::Height(_) => g.verts[g.width * k + g.width - 1].xyz,
        }
    };
    let edge_error = |surfs: &[Surf], e: Edge, k: usize| -> f32 {
        let g = surfs[g1num].grid.as_ref().unwrap();
        let table = match e { Edge::Width(_) => &g.width_lod_error, Edge::Height(_) => &g.height_lod_error };
        // The backward passes read one past the end in C; the
        // value only lands in the inserted line's lod error.
        table.get(k).copied().unwrap_or(0.0)
    };
    let merged = |surfs: &[Surf], e: Edge| -> bool {
        let g = surfs[g1num].grid.as_ref().unwrap();
        match e {
            Edge::Width(0) => merged_width_points(g, 0),
            Edge::Width(_) => merged_width_points(g, (g.height - 1) * g.width),
            Edge::Height(0) => merged_height_points(g, 0),
            Edge::Height(_) => merged_height_points(g, g.width - 1),
        }
    };
    // (edge, backward)
    let passes = [
        (Edge::Width(0), false), (Edge::Width(1), false),
        (Edge::Height(0), false), (Edge::Height(1), false),
        (Edge::Width(0), true), (Edge::Width(1), true),
        (Edge::Height(0), true), (Edge::Height(1), true),
    ];
    // The C order groups by direction kind, not by edge: both
    // width edges forward, both height edges forward, both
    // width edges backward, both height edges backward. That
    // is the order above.
    for (edge, backward) in passes {
        if merged(surfs, edge) { continue; }
        let len = edge_len(edge);
        let mut ks: Vec<usize> = Vec::new();
        if backward {
            let mut k = len - 1;
            while k > 1 { ks.push(k); k -= 2; }
        } else {
            let mut k = 0;
            while k + 2 < len { ks.push(k); k += 2; }
        }
        for k in ks {
            let (a, b, mid, err) = if backward {
                (edge_at(surfs, edge, k), edge_at(surfs, edge, k - 2),
                 edge_at(surfs, edge, k - 1), edge_error(surfs, edge, k + 1))
            } else {
                (edge_at(surfs, edge, k), edge_at(surfs, edge, k + 2),
                 edge_at(surfs, edge, k + 1), edge_error(surfs, edge, k + 1))
            };
            // grid2 width edges, then height edges.
            for m in 0..2 {
                let (w2, h2) = {
                    let g = surfs[g2num].grid.as_ref().unwrap();
                    (g.width, g.height)
                };
                if w2 >= 65 { break; }
                let offset2 = if m == 1 { (h2 - 1) * w2 } else { 0 };
                for l in 0..w2 - 1 {
                    let (p, q) = {
                        let g = surfs[g2num].grid.as_ref().unwrap();
                        (g.verts[l + offset2].xyz, g.verts[l + 1 + offset2].xyz)
                    };
                    if !close(a, p) || !close(b, q) || same_point(p, q) { continue; }
                    let row = if m == 1 { h2 - 1 } else { 0 };
                    let g = surfs[g2num].grid.as_mut().unwrap();
                    grid_insert_column(g, l + 1, row, mid, err);
                    g.lod_stitched = false;
                    return true;
                }
            }
            for m in 0..2 {
                let (w2, h2) = {
                    let g = surfs[g2num].grid.as_ref().unwrap();
                    (g.width, g.height)
                };
                if h2 >= 65 { break; }
                let offset2 = if m == 1 { w2 - 1 } else { 0 };
                for l in 0..h2 - 1 {
                    let (p, q) = {
                        let g = surfs[g2num].grid.as_ref().unwrap();
                        (g.verts[w2 * l + offset2].xyz, g.verts[w2 * (l + 1) + offset2].xyz)
                    };
                    if !close(a, p) || !close(b, q) || same_point(p, q) { continue; }
                    let column = if m == 1 { w2 - 1 } else { 0 };
                    let g = surfs[g2num].grid.as_mut().unwrap();
                    grid_insert_row(g, l + 1, column, mid, err);
                    g.lod_stitched = false;
                    return true;
                }
            }
        }
    }
    false
}
fn stitch_all(surfs: &mut [Surf]) {
    loop {
        let mut stitched = false;
        for i in 0..surfs.len() {
            if surfs[i].kind != Kind::Grid { continue; }
            if surfs[i].grid.as_ref().unwrap().lod_stitched { continue; }
            surfs[i].grid.as_mut().unwrap().lod_stitched = true;
            stitched = true;
            // R_TryStitchingPatch
            let (lod_radius, lod_origin) = {
                let g = surfs[i].grid.as_ref().unwrap();
                (g.lod_radius, g.lod_origin)
            };
            for j in 0..surfs.len() {
                if surfs[j].kind != Kind::Grid { continue; }
                let g = surfs[j].grid.as_ref().unwrap();
                if g.lod_radius != lod_radius || g.lod_origin != lod_origin { continue; }
                while stitch_patches(surfs, i, j) {}
            }
        }
        if !stitched { break; }
    }
}

struct ShaderInfo2 { name: Vec<u8>, surface_flags: i32, contents: i32 }
struct MapData {
    shaders: Vec<ShaderInfo2>,
    surfaces: Vec<Surf>,
    models: Vec<formats::bsp::Model>,
    planes: Vec<formats::bsp::Plane>,
    nodes: Vec<formats::bsp::NodeInfo>,
    leaves: Vec<formats::bsp::LeafInfo>,
    leaf_surfaces: Vec<i32>,
    entities: Vec<u8>,
    light_grid: Vec<u8>,
    visibility: Vec<u8>,
}
// R_LoadSurfaces and friends, with the drivers' stubs: shader
// identity is the map shader number, tangents are not made,
// colors are not packed. subdivisions is r_subdivisions (4).
fn load_map(bytes: &[u8]) -> MapData {
    use formats::bsp::{Bsp, Lump};
    let bsp = Bsp::open(bytes).expect("a map");
    let shaders: Vec<ShaderInfo2> = bsp.records::<formats::bsp::ShaderInfo>(Lump::Shaders)
        .expect("shaders").iter().map(|s| ShaderInfo2 {
            name: s.name.iter().take_while(|&&c| c != 0).copied().collect(),
            surface_flags: s.surface_flags,
            contents: s.contents,
        }).collect();
    let draw_verts: Vec<formats::bsp::DrawVert> =
        bsp.records::<formats::bsp::DrawVert>(Lump::Vertices).expect("verts").iter().collect();
    let draw_indexes: Vec<i32> =
        bsp.records::<i32>(Lump::DrawIndexes).expect("indexes").iter().collect();
    let mut surfaces = Vec::new();
    for ds in bsp.records::<formats::bsp::FullSurface>(Lump::Surfaces).expect("surfaces").iter() {
        let fog_index = ds.fog_num + 1;
        let mut surf = Surf {
            kind: Kind::Skip, verts: Vec::new(), indexes: Vec::new(),
            cull_plane: None, cull_type: 0, bounds: clear_bounds(),
            center: [0.0; 3], radius: 0.0, fog_index,
            shader_num: ds.shader_num, default_shader: false, grid: None,
        };
        let vert_at = |i: i32| -> Vert {
            let dv = &draw_verts[i as usize];
            Vert { xyz: dv.xyz, normal: pack_normal(dv.normal) }
        };
        let copy_indexes = |num_verts: i32| -> Vec<u16> {
            let mut indexes = Vec::new();
            let mut i = 0;
            while i < ds.num_indexes {
                let tri = [0, 1, 2].map(|j| draw_indexes[(ds.first_index + i + j) as usize]);
                for &t in &tri {
                    if t >= num_verts { panic!("Bad index in face surface"); }
                }
                if tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2] {
                    indexes.extend(tri.iter().map(|&t| t as u16));
                }
                i += 3;
            }
            indexes
        };
        match ds.surface_type {
            2 => { // MST_PATCH, ParseMesh
                if shaders[ds.shader_num as usize].surface_flags & 0x80 != 0 {
                    surf.kind = Kind::Skip; // SURF_NODRAW
                } else {
                    let (width, height) = (ds.patch_width, ds.patch_height);
                    if width < 0 || width > 32 || height < 0 || height > 32 {
                        panic!("ParseMesh: bad size");
                    }
                    let control: Vec<render::GridVertex> = (0..width * height).map(|i| {
                        let dv = &draw_verts[(ds.first_vert + i) as usize];
                        render::GridVertex { xyz: dv.xyz, ..Default::default() }
                    }).collect();
                    let grid = render::PatchGrid::subdivide(&control, width as usize, 4.0);
                    let rows: Vec<Vec<Vert>> = grid.rows.iter().map(|row| row.iter()
                        .map(|v| Vert { xyz: v.xyz, normal: [0; 3] }).collect()).collect();
                    let mut g = grid_from_rows(rows, grid.errors);
                    let bounds = [ds.lightmap_vecs[0], ds.lightmap_vecs[1]];
                    g.lod_origin = scale(add(bounds[0], bounds[1]), 0.5);
                    g.lod_radius = length(sub(bounds[0], g.lod_origin));
                    let (cbounds, center, radius) = grid_bounds(&g);
                    surf.kind = Kind::Grid;
                    surf.cull_type = 1 | 2;
                    surf.bounds = cbounds;
                    surf.center = center;
                    surf.radius = radius;
                    surf.grid = Some(Box::new(g));
                }
            }
            3 => { // MST_TRIANGLE_SOUP, ParseTriSurf
                surf.kind = Kind::Triangles;
                surf.cull_type = 1;
                for i in 0..ds.num_verts {
                    let v = vert_at(ds.first_vert + i);
                    add_point(&mut surf.bounds, v.xyz);
                    surf.verts.push(v);
                }
                surf.indexes = copy_indexes(ds.num_verts);
            }
            1 => { // MST_PLANAR, ParseFace
                surf.default_shader = ds.num_verts > 64;
                let num_verts = ds.num_verts.min(64);
                surf.kind = Kind::Face;
                surf.cull_type = 4 | 1;
                for i in 0..num_verts {
                    let v = vert_at(ds.first_vert + i);
                    add_point(&mut surf.bounds, v.xyz);
                    surf.verts.push(v);
                }
                surf.indexes = copy_indexes(num_verts);
                let normal = ds.lightmap_vecs[2];
                let dist = dot(surf.verts[0].xyz, normal);
                surf.cull_plane = Some((normal, dist));
            }
            4 => { // MST_FLARE, ParseFlare
                surf.kind = Kind::Flare;
                surf.cull_type = 0;
                surf.center = ds.lightmap_origin;
            }
            _ => panic!("Bad surfaceType"),
        }
        surfaces.push(surf);
    }
    stitch_all(&mut surfaces);
    // R_FixSharedVertexLodError only moves lod errors, which no
    // answer here reads.
    MapData {
        shaders,
        surfaces,
        models: bsp.records::<formats::bsp::Model>(Lump::Models).expect("models").iter().collect(),
        planes: bsp.records::<formats::bsp::Plane>(Lump::Planes).expect("planes").iter().collect(),
        nodes: bsp.records::<formats::bsp::NodeInfo>(Lump::Nodes).expect("nodes").iter().collect(),
        leaves: bsp.records::<formats::bsp::LeafInfo>(Lump::Leaves).expect("leaves").iter().collect(),
        leaf_surfaces: bsp.records::<i32>(Lump::LeafSurfaces).expect("leaf surfaces").iter().collect(),
        entities: bsp.bytes(Lump::Entities).expect("entities").to_vec(),
        light_grid: bsp.bytes(Lump::LightGrid).expect("light grid").to_vec(),
        visibility: bsp.bytes(Lump::Visibility).expect("visibility").to_vec(),
    }
}
// COM_Parse, as R_LoadEntities uses it.
struct Tokens<'a> { data: &'a [u8], at: usize }
impl<'a> Tokens<'a> {
    fn next(&mut self) -> Vec<u8> {
        loop {
            while self.at < self.data.len() && self.data[self.at] <= b' ' {
                if self.data[self.at] == 0 { self.at = self.data.len(); break; }
                self.at += 1;
            }
            if self.at >= self.data.len() || self.data[self.at] == 0 {
                self.at = self.data.len();
                return Vec::new();
            }
            if self.data[self.at] == b'/' && self.data.get(self.at + 1) == Some(&b'/') {
                while self.at < self.data.len() && self.data[self.at] != 0 && self.data[self.at] != b'\n' {
                    self.at += 1;
                }
            } else if self.data[self.at] == b'/' && self.data.get(self.at + 1) == Some(&b'*') {
                self.at += 2;
                while self.at < self.data.len() && self.data[self.at] != 0
                    && !(self.data[self.at] == b'*' && self.data.get(self.at + 1) == Some(&b'/')) {
                    self.at += 1;
                }
                if self.at < self.data.len() && self.data[self.at] != 0 { self.at += 2; }
            } else {
                break;
            }
        }
        let mut token = Vec::new();
        if self.data[self.at] == b'"' {
            self.at += 1;
            loop {
                if self.at >= self.data.len() { break; }
                let c = self.data[self.at];
                self.at += 1;
                if c == b'"' || c == 0 { break; }
                if token.len() < 1023 { token.push(c); }
            }
            return token;
        }
        while self.at < self.data.len() && self.data[self.at] > 32 {
            if token.len() < 1023 { token.push(self.data[self.at]); }
            self.at += 1;
        }
        token
    }
}
fn sscanf_floats(value: &[u8], out: &mut [f32]) {
    let text = String::from_utf8_lossy(value);
    for (slot, word) in out.iter_mut().zip(text.split_whitespace()) {
        if let Ok(v) = word.parse::<f32>() { *slot = v; } else { break; }
    }
}
// R_LoadEntities: the worldspawn grid size, default 64 64 128.
fn grid_size(entities: &[u8]) -> V3 {
    let mut size = [64.0, 64.0, 128.0];
    let mut tokens = Tokens { data: entities, at: 0 };
    let token = tokens.next();
    if token != b"{" { return size; }
    loop {
        let key = tokens.next();
        if key.is_empty() || key == b"}" { break; }
        let value = tokens.next();
        if value.is_empty() || value == b"}" { break; }
        let lower: Vec<u8> = key.iter().map(|c| c.to_ascii_lowercase()).collect();
        if key.starts_with(b"vertexremapshader") {
            if !value.contains(&b';') { break; }
            continue;
        }
        if key.starts_with(b"remapshader") {
            if !value.contains(&b';') { break; }
            continue;
        }
        if lower == b"gridsize" {
            sscanf_floats(&value, &mut size);
            continue;
        }
    }
    size
}
