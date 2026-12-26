//! The renderer. So far: finding material definitions in the scripts of the
//! loaded packs, the shape of impact marks, the light at a point, and the
//! size and tags of models. Reading a definition works too, but nothing uses it
//! yet: in the product that is still C, like all drawing.
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod batch;
mod beam;
mod boxside;
mod brightness;
mod cull;
mod curve;
mod decal;
mod definition;
mod deform;
mod detail;
pub mod device;
mod flare;
mod fog;
mod frustum;
pub mod gpu;
mod half;
pub mod host;
mod lettering;
pub mod level;
mod library;
mod light;
pub mod material;
pub mod models;
mod motion;
mod noise;
mod order;
mod overbright;
mod patch;
mod placement;
mod portal;
pub mod programs;
mod projection;
pub mod renderer;
mod rig;
mod roundup;
pub mod scene3d;
mod shrink;
mod sky;
mod sphere;
mod sprite;
mod tangent;
pub mod textures;
pub mod typeface;
mod vector;
pub mod world;

pub use batch::{Batch, MeshVertex, PolyVertex, Quad, SurfaceVertex};
pub use beam::{Ribbon, Rings};
pub use boxside::{SidePlane, side_of_box};
pub use brightness::{Brightness, Gamma, GammaPostprocess, gamma_postprocess};
pub use cull::{Cull, Frame, Frustum, Pose, Stage};
pub use curve::{CurveView, lines_kept};
pub use decal::{MarkedWorld, Pieces, Plane, Projection, Room, Shape, Unusable};
pub use definition::{Definition, Note, Outcome, Settings, Surroundings};
pub use deform::{Clock, Deform, FlatShadow, Wiggle};
pub use detail::{Detail, Lens};
pub use flare::{Sighting, Viewpoint, sight};
pub use fog::{Density, Extent, Fog, FogSpot, FogVectors, fog_holding};
pub use frustum::{Opening, ViewPlane, bounding_planes};
pub use half::{from_half, to_half};
pub use lettering::{Glyph, Lettering};
pub use library::{MaterialLibrary, ScriptFault, ScriptSet};
pub use light::{
    Lamp, Light, LightGrid, Placement, Sample, Spacing, lamps_near_box, nearest_probe,
};
pub use motion::{Motion, TABLE_SIZE, Table, Wave};
pub use noise::Noise;
pub use order::{draw_order, draw_positions};
pub use overbright::Overbright;
pub use patch::{GRID_MAX, GridVertex, PatchGrid, mesh_normals};
pub use placement::{Camera, Entity, Seat, multiply};
pub use portal::{
    Beacon, Flat, Stance, Through, Trig, carried, look_through, perpendicular, turned,
};
pub use projection::{
    Boxed, PortalPlane, Reach, cube_face, far_clip, set_depth, set_sides, through_box,
};
pub use rig::Rig;
pub use roundup::next_power_of_two;
pub use shrink::{Content, Halver, stretch};
pub use sky::{
    BatchFull, CloudBatch, CloudCoords, GridSpan, SKY_GRID, SkyPoint, SkyReach, cloud_coords,
};
pub use sphere::Ball;
pub use sprite::{Billboard, Sprite, Viewer};
pub use tangent::{Uv, VertexFrame, picture_axes};
pub use vector::Vec3;
