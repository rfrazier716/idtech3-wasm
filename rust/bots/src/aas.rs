//! AAS world: `.aas` parsing and spatial queries.
//!
//! The file format is `engine/code/botlib/aasfile.h`; loading mirrors
//! `AAS_LoadAASFile` in `be_aas_file.c`, and the queries mirror
//! `be_aas_sample.c` (`AAS_PointAreaNum`, `AAS_TraceClientBBox`,
//! `AAS_TraceAreas`, `AAS_BBoxAreas`, `AAS_AreaInfo`, face helpers).
//!
//! Format facts that are easy to get wrong:
//!
//! * Ident is `EAAS`; versions 4 and 5 are both accepted, exactly as
//!   C accepts them (`AASVERSION_OLD` / `AASVERSION`).
//! * In version 5 the header after ident+version (BSP checksum and
//!   all 14 lumps) is XOR-obfuscated: byte `i` of that region is
//!   XORed with `i * 119` (`AAS_DData`). Version 4 headers are plain.
//!   Lump payloads are plain little-endian in both versions.
//! * The BSP checksum is compared against the running map's checksum
//!   (`sv_mapChecksum`) in C and a mismatch refuses the file. Here
//!   [`Aas::parse`] only reports it; [`Aas::parse_checked`] and
//!   [`Aas::validate_bsp_checksum`] apply the C gate when the caller
//!   has a map checksum to compare against.
//! * Index 0 of edges, faces, areas, nodes, portals and clusters is
//!   a dummy record in the file and is kept, so file indices are
//!   used verbatim everywhere. Signed face/edge indices encode
//!   orientation: negative means the back side / reversed vertices.
//! * Optimized `.aas` files (all harness maps) strip vertexes,
//!   edges and faces down to the dummy record and zero area face
//!   lists; the face/edge queries then simply find nothing.
//! * Record counts are `lump_len / record_size`, truncating a
//!   trailing partial record, as C does. Lump offsets/lengths that
//!   leave the file are an error here; C would seek/read garbage.
//!
//! Precompiled reachability is trusted as data; nothing here
//! derives reachability or clusters (named M2 divergence).
//!
//! The one query not mirrored is entity collision inside
//! `AAS_TraceClientBBox` (`AAS_AreaEntityCollision` over linked
//! entities): entities are dynamic state owned by the caller, not
//! `.aas` data, so [`Aas::trace_client_bbox`] is the `passent < 0`
//! path and always reports `ent == 0`. The BSP trace
//! (`AAS_Trace` in `be_aas_bspq3.c`) is likewise not here: it
//! forwards to the engine collision world, not the AAS tree.

use alloc::vec::Vec;
use core::fmt;

use crate::Vec3;

/// `AASID`: bytes `E`, `A`, `A`, `S` little-endian.
pub const IDENT: i32 =
    (('S' as i32) << 24) | (('A' as i32) << 16) | (('A' as i32) << 8) | 'E' as i32;
/// Current `.aas` version.
pub const VERSION: i32 = 5;
/// Older `.aas` version C still accepts (plain, unobfuscated header).
pub const VERSION_OLD: i32 = 4;
/// Number of header lumps.
pub const LUMPS: usize = 14;

pub const LUMP_BBOXES: usize = 0;
pub const LUMP_VERTEXES: usize = 1;
pub const LUMP_PLANES: usize = 2;
pub const LUMP_EDGES: usize = 3;
pub const LUMP_EDGEINDEX: usize = 4;
pub const LUMP_FACES: usize = 5;
pub const LUMP_FACEINDEX: usize = 6;
pub const LUMP_AREAS: usize = 7;
pub const LUMP_AREASETTINGS: usize = 8;
pub const LUMP_REACHABILITY: usize = 9;
pub const LUMP_NODES: usize = 10;
pub const LUMP_PORTALS: usize = 11;
pub const LUMP_PORTALINDEX: usize = 12;
pub const LUMP_CLUSTERS: usize = 13;

// Presence types (`aasfile.h`).
pub const PRESENCE_NONE: i32 = 1;
pub const PRESENCE_NORMAL: i32 = 2;
pub const PRESENCE_CROUCH: i32 = 4;

// Travel types; the low 24 bits of a reachability `traveltype`.
pub const MAX_TRAVELTYPES: i32 = 32;
pub const TRAVEL_INVALID: i32 = 1;
pub const TRAVEL_WALK: i32 = 2;
pub const TRAVEL_CROUCH: i32 = 3;
pub const TRAVEL_BARRIERJUMP: i32 = 4;
pub const TRAVEL_JUMP: i32 = 5;
pub const TRAVEL_LADDER: i32 = 6;
pub const TRAVEL_WALKOFFLEDGE: i32 = 7;
pub const TRAVEL_SWIM: i32 = 8;
pub const TRAVEL_WATERJUMP: i32 = 9;
pub const TRAVEL_TELEPORT: i32 = 10;
pub const TRAVEL_ELEVATOR: i32 = 11;
pub const TRAVEL_ROCKETJUMP: i32 = 12;
pub const TRAVEL_BFGJUMP: i32 = 13;
pub const TRAVEL_GRAPPLEHOOK: i32 = 14;
pub const TRAVEL_DOUBLEJUMP: i32 = 15;
pub const TRAVEL_RAMPJUMP: i32 = 16;
pub const TRAVEL_STRAFEJUMP: i32 = 17;
pub const TRAVEL_JUMPPAD: i32 = 18;
pub const TRAVEL_FUNCBOB: i32 = 19;
/// Mask extracting the travel type from a `traveltype` word.
pub const TRAVELTYPE_MASK: i32 = 0x00ff_ffff;
/// Reachability is not for team 1.
pub const TRAVELFLAG_NOTTEAM1: i32 = 1 << 24;
/// Reachability is not for team 2. (C defines this as `2 << 24`.)
pub const TRAVELFLAG_NOTTEAM2: i32 = 2 << 24;

// Face flags.
pub const FACE_SOLID: i32 = 1;
pub const FACE_LADDER: i32 = 2;
pub const FACE_GROUND: i32 = 4;
pub const FACE_GAP: i32 = 8;
pub const FACE_LIQUID: i32 = 16;
pub const FACE_LIQUIDSURFACE: i32 = 32;
pub const FACE_BRIDGE: i32 = 64;

// Area contents.
pub const AREACONTENTS_WATER: i32 = 1;
pub const AREACONTENTS_LAVA: i32 = 2;
pub const AREACONTENTS_SLIME: i32 = 4;
pub const AREACONTENTS_CLUSTERPORTAL: i32 = 8;
pub const AREACONTENTS_TELEPORTAL: i32 = 16;
pub const AREACONTENTS_ROUTEPORTAL: i32 = 32;
pub const AREACONTENTS_TELEPORTER: i32 = 64;
pub const AREACONTENTS_JUMPPAD: i32 = 128;
pub const AREACONTENTS_DONOTENTER: i32 = 256;
pub const AREACONTENTS_VIEWPORTAL: i32 = 512;
pub const AREACONTENTS_MOVER: i32 = 1024;
pub const AREACONTENTS_NOTTEAM1: i32 = 2048;
pub const AREACONTENTS_NOTTEAM2: i32 = 4096;
pub const AREACONTENTS_MODELNUMSHIFT: i32 = 24;
pub const AREACONTENTS_MAXMODELNUM: i32 = 0xff;
pub const AREACONTENTS_MODELNUM: i32 = AREACONTENTS_MAXMODELNUM << AREACONTENTS_MODELNUMSHIFT;

// Area flags.
pub const AREA_GROUNDED: i32 = 1;
pub const AREA_LADDER: i32 = 2;
pub const AREA_LIQUID: i32 = 4;
pub const AREA_DISABLED: i32 = 8;
pub const AREA_BRIDGE: i32 = 16;

const HEADER_LEN: usize = 12 + LUMPS * 8;
const BBOX_LEN: usize = 32;
const VERTEX_LEN: usize = 12;
const PLANE_LEN: usize = 20;
const EDGE_LEN: usize = 8;
const FACE_LEN: usize = 24;
const AREA_LEN: usize = 48;
const AREASETTINGS_LEN: usize = 28;
/// 3i + 6f + i + u16 + 2 bytes of struct padding.
const REACHABILITY_LEN: usize = 44;
const NODE_LEN: usize = 12;
const PORTAL_LEN: usize = 20;
const CLUSTER_LEN: usize = 16;

/// One header lump: where a record array lives in the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lump {
    pub offset: i32,
    pub length: i32,
}

/// Bounding box for a presence type (`aas_bbox_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BBox {
    pub presencetype: i32,
    pub flags: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
}

/// Plane (`aas_plane_t`); planes come in opposite pairs, `n ^ 1`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plane {
    pub normal: Vec3,
    pub dist: f32,
    pub plane_type: i32,
}

/// Edge (`aas_edge_t`): two vertex indices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edge {
    pub v: [i32; 2],
}

/// Face bounding an area (`aas_face_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Face {
    pub planenum: i32,
    pub faceflags: i32,
    pub numedges: i32,
    pub firstedge: i32,
    pub frontarea: i32,
    pub backarea: i32,
}

/// Convex area (`aas_area_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub areanum: i32,
    pub numfaces: i32,
    pub firstface: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub center: Vec3,
}

/// Area settings (`aas_areasettings_t`). A negative `cluster` means
/// the area is the portal `-cluster`; cluster 0 areas take no part
/// in routing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AreaSettings {
    pub contents: i32,
    pub areaflags: i32,
    pub presencetype: i32,
    pub cluster: i32,
    pub clusterareanum: i32,
    pub numreachableareas: i32,
    pub firstreachablearea: i32,
}

/// One precompiled inter-area movement (`aas_reachability_t`).
/// `traveltime` is in centiseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reachability {
    pub areanum: i32,
    pub facenum: i32,
    pub edgenum: i32,
    pub start: Vec3,
    pub end: Vec3,
    pub traveltype: i32,
    pub traveltime: u16,
}

/// BSP node (`aas_node_t`). Children: positive is a node, negative
/// is area `-child`, zero is a solid leaf.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Node {
    pub planenum: i32,
    pub children: [i32; 2],
}

/// Cluster portal (`aas_portal_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Portal {
    pub areanum: i32,
    pub frontcluster: i32,
    pub backcluster: i32,
    pub clusterareanum: [i32; 2],
}

/// Cluster (`aas_cluster_t`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cluster {
    pub numareas: i32,
    pub numreachabilityareas: i32,
    pub numportals: i32,
    pub firstportal: i32,
}

/// Why a file is not a usable `.aas`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Shorter than the 124-byte header.
    TooShort,
    /// Ident is not `EAAS`; carries the ident found.
    BadIdent(i32),
    /// Version is neither 4 nor 5; carries the version found.
    BadVersion(i32),
    /// Header BSP checksum differs from the expected map checksum.
    BspChecksumMismatch { expected: i32, actual: i32 },
    /// A lump's offset/length leaves the file (or is negative).
    LumpOutOfBounds { lump: usize },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooShort => write!(f, "aas file shorter than its header"),
            Error::BadIdent(ident) => write!(f, "not an AAS file (ident {ident:#x})"),
            Error::BadVersion(version) => {
                write!(f, "aas file is version {version}, not {VERSION}")
            }
            Error::BspChecksumMismatch { expected, actual } => {
                write!(
                    f,
                    "aas file is out of date (bsp checksum {actual}, map {expected})"
                )
            }
            Error::LumpOutOfBounds { lump } => write!(f, "aas lump {lump} leaves the file"),
        }
    }
}

/// A parsed `.aas` world. All arrays keep file indices, dummy
/// record 0 included.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aas {
    pub version: i32,
    pub bsp_checksum: i32,
    pub lumps: [Lump; LUMPS],
    pub bboxes: Vec<BBox>,
    pub vertexes: Vec<Vec3>,
    pub planes: Vec<Plane>,
    pub edges: Vec<Edge>,
    pub edge_index: Vec<i32>,
    pub faces: Vec<Face>,
    pub face_index: Vec<i32>,
    pub areas: Vec<Area>,
    pub area_settings: Vec<AreaSettings>,
    pub reachability: Vec<Reachability>,
    pub nodes: Vec<Node>,
    pub portals: Vec<Portal>,
    pub portal_index: Vec<i32>,
    pub clusters: Vec<Cluster>,
}

fn int(bytes: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn float(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

fn vec3(bytes: &[u8], at: usize) -> Vec3 {
    [float(bytes, at), float(bytes, at + 4), float(bytes, at + 8)]
}

fn records<T>(bytes: &[u8], size: usize, mut read: impl FnMut(&[u8]) -> T) -> Vec<T> {
    bytes.chunks_exact(size).map(&mut read).collect()
}

impl Aas {
    /// Parse a `.aas` file. The BSP checksum is reported in
    /// [`Aas::bsp_checksum`], not gated on; see
    /// [`Aas::parse_checked`].
    pub fn parse(file: &[u8]) -> Result<Aas, Error> {
        if file.len() < HEADER_LEN {
            return Err(Error::TooShort);
        }
        let ident = int(file, 0);
        if ident != IDENT {
            return Err(Error::BadIdent(ident));
        }
        let version = int(file, 4);
        if version != VERSION_OLD && version != VERSION {
            return Err(Error::BadVersion(version));
        }
        // AAS_DData: version 5 obfuscates everything after
        // ident+version; applying it again decodes.
        let mut header = [0u8; HEADER_LEN];
        header.copy_from_slice(&file[..HEADER_LEN]);
        if version == VERSION {
            for (i, byte) in header[8..].iter_mut().enumerate() {
                *byte ^= i.wrapping_mul(119) as u8;
            }
        }
        let bsp_checksum = int(&header, 8);
        let mut lumps = [Lump::default(); LUMPS];
        for (i, lump) in lumps.iter_mut().enumerate() {
            lump.offset = int(&header, 12 + i * 8);
            lump.length = int(&header, 16 + i * 8);
        }
        let lump_bytes = |lump: usize| -> Result<&[u8], Error> {
            let Lump { offset, length } = lumps[lump];
            let (Ok(offset), Ok(length)) = (usize::try_from(offset), usize::try_from(length))
            else {
                return Err(Error::LumpOutOfBounds { lump });
            };
            file.get(offset..offset.saturating_add(length))
                .ok_or(Error::LumpOutOfBounds { lump })
        };
        Ok(Aas {
            version,
            bsp_checksum,
            lumps,
            bboxes: records(lump_bytes(LUMP_BBOXES)?, BBOX_LEN, |b| BBox {
                presencetype: int(b, 0),
                flags: int(b, 4),
                mins: vec3(b, 8),
                maxs: vec3(b, 20),
            }),
            vertexes: records(lump_bytes(LUMP_VERTEXES)?, VERTEX_LEN, |b| vec3(b, 0)),
            planes: records(lump_bytes(LUMP_PLANES)?, PLANE_LEN, |b| Plane {
                normal: vec3(b, 0),
                dist: float(b, 12),
                plane_type: int(b, 16),
            }),
            edges: records(lump_bytes(LUMP_EDGES)?, EDGE_LEN, |b| Edge {
                v: [int(b, 0), int(b, 4)],
            }),
            edge_index: records(lump_bytes(LUMP_EDGEINDEX)?, 4, |b| int(b, 0)),
            faces: records(lump_bytes(LUMP_FACES)?, FACE_LEN, |b| Face {
                planenum: int(b, 0),
                faceflags: int(b, 4),
                numedges: int(b, 8),
                firstedge: int(b, 12),
                frontarea: int(b, 16),
                backarea: int(b, 20),
            }),
            face_index: records(lump_bytes(LUMP_FACEINDEX)?, 4, |b| int(b, 0)),
            areas: records(lump_bytes(LUMP_AREAS)?, AREA_LEN, |b| Area {
                areanum: int(b, 0),
                numfaces: int(b, 4),
                firstface: int(b, 8),
                mins: vec3(b, 12),
                maxs: vec3(b, 24),
                center: vec3(b, 36),
            }),
            area_settings: records(lump_bytes(LUMP_AREASETTINGS)?, AREASETTINGS_LEN, |b| {
                AreaSettings {
                    contents: int(b, 0),
                    areaflags: int(b, 4),
                    presencetype: int(b, 8),
                    cluster: int(b, 12),
                    clusterareanum: int(b, 16),
                    numreachableareas: int(b, 20),
                    firstreachablearea: int(b, 24),
                }
            }),
            reachability: records(lump_bytes(LUMP_REACHABILITY)?, REACHABILITY_LEN, |b| {
                Reachability {
                    areanum: int(b, 0),
                    facenum: int(b, 4),
                    edgenum: int(b, 8),
                    start: vec3(b, 12),
                    end: vec3(b, 24),
                    traveltype: int(b, 36),
                    traveltime: u16::from_le_bytes([b[40], b[41]]),
                }
            }),
            nodes: records(lump_bytes(LUMP_NODES)?, NODE_LEN, |b| Node {
                planenum: int(b, 0),
                children: [int(b, 4), int(b, 8)],
            }),
            portals: records(lump_bytes(LUMP_PORTALS)?, PORTAL_LEN, |b| Portal {
                areanum: int(b, 0),
                frontcluster: int(b, 4),
                backcluster: int(b, 8),
                clusterareanum: [int(b, 12), int(b, 16)],
            }),
            portal_index: records(lump_bytes(LUMP_PORTALINDEX)?, 4, |b| int(b, 0)),
            clusters: records(lump_bytes(LUMP_CLUSTERS)?, CLUSTER_LEN, |b| Cluster {
                numareas: int(b, 0),
                numreachabilityareas: int(b, 4),
                numportals: int(b, 8),
                firstportal: int(b, 12),
            }),
        })
    }

    /// Parse and apply C's BSP checksum gate: the file is refused
    /// unless its header checksum equals the map's checksum.
    pub fn parse_checked(file: &[u8], expected_bsp_checksum: i32) -> Result<Aas, Error> {
        let aas = Aas::parse(file)?;
        aas.validate_bsp_checksum(expected_bsp_checksum)?;
        Ok(aas)
    }

    /// The C checksum gate on an already-parsed file.
    pub fn validate_bsp_checksum(&self, expected_bsp_checksum: i32) -> Result<(), Error> {
        if self.bsp_checksum == expected_bsp_checksum {
            Ok(())
        } else {
            Err(Error::BspChecksumMismatch {
                expected: expected_bsp_checksum,
                actual: self.bsp_checksum,
            })
        }
    }
}

/// `aas_areainfo_t` (`AAS_AreaInfo`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AreaInfo {
    pub cluster: i32,
    pub contents: i32,
    pub flags: i32,
    pub presencetype: i32,
    pub mins: Vec3,
    pub maxs: Vec3,
    pub center: Vec3,
}

/// `aas_trace_t` (`AAS_TraceClientBBox`, entity collision excluded;
/// see the module docs).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Trace {
    pub startsolid: bool,
    /// 1.0 = nothing hit.
    pub fraction: f32,
    pub endpos: Vec3,
    /// Entity blocking the trace; always 0 here.
    pub ent: i32,
    /// Last area the trace was in (0 if none).
    pub lastarea: i32,
    /// Area blocking the trace (0 if none / solid leaf).
    pub area: i32,
    /// Plane hit, oriented so its normal faces the trace start.
    pub planenum: i32,
}

pub(crate) fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Square root for `no_std`: bit-hack seed, Newton steps in `f64`,
/// so the result is the correctly rounded `sqrtf` C computes.
pub(crate) fn sqrt(value: f32) -> f32 {
    if value <= 0.0 || value.is_nan() {
        return if value == 0.0 { 0.0 } else { value };
    }
    let mut guess = f64::from(f32::from_bits((value.to_bits() >> 1) + 0x1fc0_0000));
    let value = f64::from(value);
    for _ in 0..4 {
        guess = 0.5 * (guess + value / guess);
    }
    guess as f32
}

pub(crate) fn length(v: Vec3) -> f32 {
    sqrt(dot(v, v))
}

/// `VectorNormalize`: returns the unit vector and the original
/// length, computed C's way (`len = len_sq / sqrt(len_sq)`).
fn normalize(v: Vec3) -> (Vec3, f32) {
    let sq = dot(v, v);
    if sq == 0.0 {
        return (v, 0.0);
    }
    let ilength = 1.0 / sqrt(sq);
    (
        [v[0] * ilength, v[1] * ilength, v[2] * ilength],
        sq * ilength,
    )
}

fn index<T>(items: &[T], num: i32) -> Option<&T> {
    usize::try_from(num).ok().and_then(|i| items.get(i))
}

/// A `first..first + count` window of an index lump, empty when the
/// file's numbers leave the lump (C would read out of bounds).
fn window(items: &[i32], first: i32, count: i32) -> &[i32] {
    let (Ok(first), Ok(count)) = (usize::try_from(first), usize::try_from(count)) else {
        return &[];
    };
    items.get(first..first.saturating_add(count)).unwrap_or(&[])
}

impl Aas {
    pub fn bbox(&self, num: i32) -> Option<&BBox> {
        index(&self.bboxes, num)
    }

    pub fn vertex(&self, num: i32) -> Option<Vec3> {
        index(&self.vertexes, num).copied()
    }

    pub fn plane(&self, num: i32) -> Option<&Plane> {
        index(&self.planes, num)
    }

    pub fn edge(&self, num: i32) -> Option<&Edge> {
        index(&self.edges, num)
    }

    pub fn face(&self, num: i32) -> Option<&Face> {
        index(&self.faces, num)
    }

    pub fn area(&self, areanum: i32) -> Option<&Area> {
        index(&self.areas, areanum)
    }

    pub fn settings(&self, areanum: i32) -> Option<&AreaSettings> {
        index(&self.area_settings, areanum)
    }

    pub fn reachability(&self, num: i32) -> Option<&Reachability> {
        index(&self.reachability, num)
    }

    pub fn node(&self, num: i32) -> Option<&Node> {
        index(&self.nodes, num)
    }

    pub fn portal(&self, num: i32) -> Option<&Portal> {
        index(&self.portals, num)
    }

    pub fn cluster(&self, num: i32) -> Option<&Cluster> {
        index(&self.clusters, num)
    }

    /// `AAS_AreaInfo`: `None` for area 0 and out-of-range areas.
    pub fn area_info(&self, areanum: i32) -> Option<AreaInfo> {
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            return None;
        }
        let settings = self.settings(areanum)?;
        let area = self.area(areanum)?;
        Some(AreaInfo {
            cluster: settings.cluster,
            contents: settings.contents,
            flags: settings.areaflags,
            presencetype: settings.presencetype,
            mins: area.mins,
            maxs: area.maxs,
            center: area.center,
        })
    }

    pub fn area_center(&self, areanum: i32) -> Option<Vec3> {
        self.area(areanum).map(|area| area.center)
    }

    /// `(mins, maxs)` of an area.
    pub fn area_bounds(&self, areanum: i32) -> Option<(Vec3, Vec3)> {
        self.area(areanum).map(|area| (area.mins, area.maxs))
    }

    pub fn area_contents(&self, areanum: i32) -> Option<i32> {
        self.settings(areanum).map(|settings| settings.contents)
    }

    pub fn area_flags(&self, areanum: i32) -> Option<i32> {
        self.settings(areanum).map(|settings| settings.areaflags)
    }

    /// `AAS_AreaCluster`: 0 for area 0 and out-of-range areas.
    pub fn area_cluster(&self, areanum: i32) -> i32 {
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            return 0;
        }
        self.settings(areanum)
            .map_or(0, |settings| settings.cluster)
    }

    /// `AAS_AreaPresenceType`: 0 for area 0 and out-of-range areas.
    pub fn area_presence_type(&self, areanum: i32) -> i32 {
        if areanum <= 0 || areanum as usize >= self.areas.len() {
            return 0;
        }
        self.settings(areanum)
            .map_or(0, |settings| settings.presencetype)
    }

    /// Signed face indices bounding an area (negative = the face
    /// plane normal points out of the area).
    pub fn area_face_index(&self, areanum: i32) -> &[i32] {
        match self.area(areanum) {
            Some(area) => window(&self.face_index, area.firstface, area.numfaces),
            None => &[],
        }
    }

    /// `(signed face index, face)` pairs bounding an area.
    pub fn area_faces(&self, areanum: i32) -> impl Iterator<Item = (i32, &Face)> {
        self.area_face_index(areanum)
            .iter()
            .filter_map(|&signed| self.face(signed.abs()).map(|face| (signed, face)))
    }

    /// Signed edge indices bounding a face (negative = reversed).
    pub fn face_edge_index(&self, facenum: i32) -> &[i32] {
        match self.face(facenum) {
            Some(face) => window(&self.edge_index, face.firstedge, face.numedges),
            None => &[],
        }
    }

    /// `(signed edge index, edge)` pairs bounding a face.
    pub fn face_edges(&self, facenum: i32) -> impl Iterator<Item = (i32, &Edge)> {
        self.face_edge_index(facenum)
            .iter()
            .filter_map(|&signed| self.edge(signed.abs()).map(|edge| (signed, edge)))
    }

    /// The two vertices of a signed edge index, in winding order.
    pub fn edge_vertexes(&self, signed_edgenum: i32) -> Option<(Vec3, Vec3)> {
        let edge = self.edge(signed_edgenum.abs())?;
        let first = usize::from(signed_edgenum < 0);
        Some((self.vertex(edge.v[first])?, self.vertex(edge.v[1 - first])?))
    }

    /// Winding vertices of a face, in edge order.
    pub fn face_vertexes(&self, facenum: i32) -> Vec<Vec3> {
        self.face_edge_index(facenum)
            .iter()
            .filter_map(|&signed| self.edge_vertexes(signed).map(|(first, _)| first))
            .collect()
    }

    /// `AAS_FacePlane`.
    pub fn face_plane(&self, facenum: i32) -> Option<(Vec3, f32)> {
        let face = self.face(facenum)?;
        let plane = self.plane(face.planenum)?;
        Some((plane.normal, plane.dist))
    }

    /// Reachabilities leaving an area, in file order.
    pub fn area_reachabilities(&self, areanum: i32) -> &[Reachability] {
        let Some(settings) = self.settings(areanum) else {
            return &[];
        };
        let (Ok(first), Ok(count)) = (
            usize::try_from(settings.firstreachablearea),
            usize::try_from(settings.numreachableareas),
        ) else {
            return &[];
        };
        self.reachability
            .get(first..first.saturating_add(count))
            .unwrap_or(&[])
    }

    /// Portal numbers of a cluster, in file order.
    pub fn cluster_portals(&self, clusternum: i32) -> &[i32] {
        match self.cluster(clusternum) {
            Some(cluster) => window(&self.portal_index, cluster.firstportal, cluster.numportals),
            None => &[],
        }
    }

    /// `AAS_PointAreaNum`: walk the BSP from node 1; a point exactly
    /// on a plane goes to the back child. Returns 0 in solid (and
    /// for a corrupt tree, where C would walk out of bounds; the
    /// step cap also stops cyclic node graphs C would spin on).
    pub fn point_area(&self, point: Vec3) -> i32 {
        let mut nodenum = 1;
        for _ in 0..=self.nodes.len() {
            if nodenum <= 0 {
                return -nodenum;
            }
            let Some(node) = self.node(nodenum) else {
                return 0;
            };
            let Some(plane) = self.plane(node.planenum) else {
                return 0;
            };
            let dist = dot(point, plane.normal) - plane.dist;
            nodenum = node.children[usize::from(dist <= 0.0)];
        }
        0
    }

    /// `AAS_PointPresenceType`: `PRESENCE_NONE` in solid.
    pub fn point_presence_type(&self, point: Vec3) -> i32 {
        let areanum = self.point_area(point);
        if areanum == 0 {
            return PRESENCE_NONE;
        }
        self.settings(areanum)
            .map_or(PRESENCE_NONE, |settings| settings.presencetype)
    }

    /// `AAS_PresenceTypeBoundingBox`. C treats every unknown
    /// presence type (including `PRESENCE_NONE`) as crouch, after a
    /// fatal-error print; the box is the crouch box either way.
    /// Note the crouch `maxs[2]` here is 8, while the `.aas` bbox
    /// lump records 16: C's code and C's data disagree, both kept.
    pub fn presence_bbox(presencetype: i32) -> (Vec3, Vec3) {
        if presencetype == PRESENCE_NORMAL {
            ([-15.0, -15.0, -24.0], [15.0, 15.0, 32.0])
        } else {
            ([-15.0, -15.0, -24.0], [15.0, 15.0, 8.0])
        }
    }

    /// `AAS_BoxOriginDistanceFromPlane`.
    pub fn box_origin_distance_from_plane(normal: Vec3, mins: Vec3, maxs: Vec3, side: i32) -> f32 {
        const BBOX_NORMAL_EPSILON: f32 = 0.001;
        let mut v1 = [0.0; 3];
        for i in 0..3 {
            v1[i] = if normal[i] > BBOX_NORMAL_EPSILON {
                if side != 0 { maxs[i] } else { mins[i] }
            } else if normal[i] < -BBOX_NORMAL_EPSILON {
                if side != 0 { mins[i] } else { maxs[i] }
            } else {
                0.0
            };
        }
        dot(v1, [-normal[0], -normal[1], -normal[2]])
    }

    /// `AAS_BoxOnPlaneSide2`: bit 1 = front side, bit 2 = back.
    pub fn box_on_plane_side(&self, absmins: Vec3, absmaxs: Vec3, plane: &Plane) -> i32 {
        let mut corners = [[0.0; 3]; 2];
        for i in 0..3 {
            if plane.normal[i] < 0.0 {
                corners[0][i] = absmins[i];
                corners[1][i] = absmaxs[i];
            } else {
                corners[1][i] = absmins[i];
                corners[0][i] = absmaxs[i];
            }
        }
        let dist1 = dot(plane.normal, corners[0]) - plane.dist;
        let dist2 = dot(plane.normal, corners[1]) - plane.dist;
        let mut sides = 0;
        if dist1 >= 0.0 {
            sides = 1;
        }
        if dist2 < 0.0 {
            sides |= 2;
        }
        sides
    }

    /// `AAS_BBoxAreas`: areas the box overlaps, in C's link-list
    /// order (reverse discovery order, duplicates removed), capped
    /// at `maxareas`.
    pub fn bbox_areas(&self, absmins: Vec3, absmaxs: Vec3, maxareas: usize) -> Vec<i32> {
        let mut found: Vec<i32> = Vec::new();
        let mut stack: Vec<i32> = alloc::vec![1];
        // Step cap: a cyclic node graph would spin C forever.
        let mut steps = 0usize;
        while let Some(nodenum) = stack.pop() {
            steps += 1;
            if steps > 1 << 20 {
                break;
            }
            if nodenum < 0 {
                if !found.contains(&-nodenum) {
                    found.push(-nodenum);
                }
                continue;
            }
            if nodenum == 0 {
                continue;
            }
            let Some(node) = self.node(nodenum) else {
                continue;
            };
            let Some(plane) = self.plane(node.planenum) else {
                continue;
            };
            let side = self.box_on_plane_side(absmins, absmaxs, plane);
            if side & 1 != 0 {
                stack.push(node.children[0]);
            }
            if stack.len() >= 127 {
                break;
            }
            if side & 2 != 0 {
                stack.push(node.children[1]);
            }
            if stack.len() >= 127 {
                break;
            }
        }
        found.reverse();
        found.truncate(maxareas);
        found
    }

    /// `AAS_PointInsideFace`.
    pub fn point_inside_face(&self, facenum: i32, point: Vec3, epsilon: f32) -> bool {
        let Some(face) = self.face(facenum) else {
            return false;
        };
        let Some(plane) = self.plane(face.planenum) else {
            return false;
        };
        self.inside_face(face, plane.normal, point, epsilon)
    }

    /// `AAS_InsideFace` with an explicit face normal.
    pub fn inside_face(&self, face: &Face, pnormal: Vec3, point: Vec3, epsilon: f32) -> bool {
        for &edgenum in window(&self.edge_index, face.firstedge, face.numedges) {
            let Some((v0, v1)) = self.edge_vertexes(edgenum) else {
                return false;
            };
            let edgevec = sub(v1, v0);
            let pointvec = sub(point, v0);
            // CrossProduct(edgevec, pnormal)
            let sepnormal = [
                edgevec[1] * pnormal[2] - edgevec[2] * pnormal[1],
                edgevec[2] * pnormal[0] - edgevec[0] * pnormal[2],
                edgevec[0] * pnormal[1] - edgevec[1] * pnormal[0],
            ];
            if dot(pointvec, sepnormal) < -epsilon {
                return false;
            }
        }
        true
    }

    /// `AAS_AreaGroundFace`: the ground face of the area the point
    /// is over, as an unsigned face number.
    pub fn area_ground_face(&self, areanum: i32, point: Vec3) -> Option<i32> {
        for (signed, face) in self.area_faces(areanum) {
            if face.faceflags & FACE_GROUND == 0 {
                continue;
            }
            let plane = self.plane(face.planenum)?;
            let normal = if plane.normal[2] < 0.0 {
                [0.0, 0.0, -1.0]
            } else {
                [0.0, 0.0, 1.0]
            };
            if self.inside_face(face, normal, point, 0.01) {
                return Some(signed.abs());
            }
        }
        None
    }

    /// `AAS_TraceEndFace`: the face of `trace.lastarea` lying in
    /// the hit plane and containing `trace.endpos`.
    pub fn trace_end_face(&self, trace: &Trace) -> Option<i32> {
        if trace.startsolid {
            return None;
        }
        for (signed, face) in self.area_faces(trace.lastarea) {
            if (face.planenum & !1) != (trace.planenum & !1) {
                continue;
            }
            let plane = self.plane(face.planenum)?;
            if self.inside_face(face, plane.normal, trace.endpos, 0.01) {
                return Some(signed.abs());
            }
        }
        None
    }

    /// `AAS_TraceAreas`: `(areanum, entry point)` for every area
    /// the segment passes through, in order, capped at `maxareas`.
    /// Solid stretches contribute nothing.
    pub fn trace_areas(&self, start: Vec3, end: Vec3, maxareas: usize) -> Vec<(i32, Vec3)> {
        let mut areas: Vec<(i32, Vec3)> = Vec::new();
        if maxareas == 0 {
            return areas;
        }
        #[derive(Clone, Copy)]
        struct Piece {
            start: Vec3,
            end: Vec3,
            planenum: i32,
            nodenum: i32,
        }
        let mut stack = alloc::vec![Piece {
            start,
            end,
            planenum: 0,
            nodenum: 1,
        }];
        let mut steps = 0usize;
        while let Some(piece) = stack.pop() {
            steps += 1;
            if steps > 1 << 20 {
                return areas;
            }
            if piece.nodenum < 0 {
                areas.push((-piece.nodenum, piece.start));
                if areas.len() >= maxareas {
                    return areas;
                }
                continue;
            }
            if piece.nodenum == 0 {
                continue;
            }
            let Some(node) = self.node(piece.nodenum) else {
                continue;
            };
            let Some(plane) = self.plane(node.planenum) else {
                continue;
            };
            let front = dot(piece.start, plane.normal) - plane.dist;
            let back = dot(piece.end, plane.normal) - plane.dist;
            if front > 0.0 && back > 0.0 {
                stack.push(Piece {
                    nodenum: node.children[0],
                    ..piece
                });
            } else if front <= 0.0 && back <= 0.0 {
                stack.push(Piece {
                    nodenum: node.children[1],
                    ..piece
                });
            } else {
                let frac = (front / (front - back)).clamp(0.0, 1.0);
                let mid = [
                    piece.start[0] + (piece.end[0] - piece.start[0]) * frac,
                    piece.start[1] + (piece.end[1] - piece.start[1]) * frac,
                    piece.start[2] + (piece.end[2] - piece.start[2]) * frac,
                ];
                let side = usize::from(front < 0.0);
                // Far piece first, so the near piece pops first.
                stack.push(Piece {
                    start: mid,
                    end: piece.end,
                    planenum: node.planenum,
                    nodenum: node.children[1 - side],
                });
                if stack.len() >= 127 {
                    return areas;
                }
                stack.push(Piece {
                    start: piece.start,
                    end: mid,
                    planenum: piece.planenum,
                    nodenum: node.children[side],
                });
            }
            if stack.len() >= 127 {
                return areas;
            }
        }
        areas
    }

    /// `AAS_TraceClientBBox` without entity collision (the
    /// `passent < 0` path): sweep a point through the AAS tree,
    /// stopping where it would enter solid or an area that does
    /// not admit `presencetype`. Split points are nudged
    /// `TRACEPLANE_EPSILON` (0.125) to the near side and the
    /// reported `endpos` is backed off another 0.125 along the
    /// trace direction, exactly as C does.
    pub fn trace_client_bbox(&self, start: Vec3, end: Vec3, presencetype: i32) -> Trace {
        const TRACEPLANE_EPSILON: f32 = 0.125;
        let mut trace = Trace::default();
        #[derive(Clone, Copy)]
        struct Piece {
            start: Vec3,
            end: Vec3,
            planenum: i32,
            nodenum: i32,
        }
        let mut stack = alloc::vec![Piece {
            start,
            end,
            planenum: 0,
            nodenum: 1,
        }];
        let mut steps = 0usize;
        while let Some(piece) = stack.pop() {
            steps += 1;
            if steps > 1 << 20 {
                return trace;
            }
            if piece.nodenum < 0 {
                let areanum = -piece.nodenum;
                let admitted = self
                    .settings(areanum)
                    .is_some_and(|settings| settings.presencetype & presencetype != 0);
                if !admitted {
                    return self.trace_hit(trace, start, end, piece.start, areanum, piece.planenum);
                }
                trace.lastarea = areanum;
                continue;
            }
            if piece.nodenum == 0 {
                return self.trace_hit(trace, start, end, piece.start, 0, piece.planenum);
            }
            let Some(node) = self.node(piece.nodenum) else {
                continue;
            };
            let Some(plane) = self.plane(node.planenum) else {
                continue;
            };
            let front = dot(piece.start, plane.normal) - plane.dist;
            let back = dot(piece.end, plane.normal) - plane.dist;
            // ON_EPSILON is 0 in C.
            if front >= 0.0 && back >= 0.0 {
                stack.push(Piece {
                    nodenum: node.children[0],
                    ..piece
                });
            } else if front < 0.0 && back < 0.0 {
                stack.push(Piece {
                    nodenum: node.children[1],
                    ..piece
                });
            } else {
                let front = if front == back { front - 0.001 } else { front };
                let frac = if front < 0.0 {
                    (front + TRACEPLANE_EPSILON) / (front - back)
                } else {
                    (front - TRACEPLANE_EPSILON) / (front - back)
                }
                .clamp(0.001, 0.999);
                let mid = [
                    piece.start[0] + (piece.end[0] - piece.start[0]) * frac,
                    piece.start[1] + (piece.end[1] - piece.start[1]) * frac,
                    piece.start[2] + (piece.end[2] - piece.start[2]) * frac,
                ];
                let side = usize::from(front < 0.0);
                stack.push(Piece {
                    start: mid,
                    end: piece.end,
                    planenum: node.planenum,
                    nodenum: node.children[1 - side],
                });
                if stack.len() >= 127 {
                    return trace;
                }
                stack.push(Piece {
                    start: piece.start,
                    end: mid,
                    planenum: piece.planenum,
                    nodenum: node.children[side],
                });
            }
            if stack.len() >= 127 {
                return trace;
            }
        }
        trace.startsolid = false;
        trace.fraction = 1.0;
        trace.endpos = end;
        trace.ent = 0;
        trace.area = 0;
        trace.planenum = 0;
        trace
    }

    /// The shared solid / wrong-presence exit of
    /// `AAS_TraceClientBBox`.
    fn trace_hit(
        &self,
        mut trace: Trace,
        start: Vec3,
        end: Vec3,
        piece_start: Vec3,
        area: i32,
        planenum: i32,
    ) -> Trace {
        let mut dir = [0.0; 3];
        let mut endpos = piece_start;
        if piece_start == start {
            trace.startsolid = true;
            trace.fraction = 0.0;
        } else {
            trace.startsolid = false;
            let (unit, total) = normalize(sub(end, start));
            dir = unit;
            trace.fraction = length(sub(piece_start, start)) / total;
            endpos = [
                piece_start[0] - 0.125 * unit[0],
                piece_start[1] - 0.125 * unit[1],
                piece_start[2] - 0.125 * unit[2],
            ];
        }
        trace.endpos = endpos;
        trace.ent = 0;
        trace.area = area;
        trace.planenum = planenum;
        // Always take the plane with normal facing the trace start.
        if let Some(plane) = self.plane(planenum)
            && dot(dir, plane.normal) > 0.0
        {
            trace.planenum ^= 1;
        }
        trace
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn put_int(out: &mut Vec<u8>, value: i32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_float(out: &mut Vec<u8>, value: f32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_vec3(out: &mut Vec<u8>, value: Vec3) {
        for component in value {
            put_float(out, component);
        }
    }

    /// Synthetic world: area 1 is x>0,y>0; area 2 is x<0 (crouch
    /// only); x>0,y<0 is solid; area 3 exists only in settings and
    /// reachability. Face 1 is the x=0 wall, face 2 a ground face.
    fn synthetic(version: i32) -> Vec<u8> {
        let mut lumps: Vec<Vec<u8>> = vec![Vec::new(); LUMPS];
        // Bboxes: normal, crouch (file records maxs z = 16).
        for (presence, flags, maxz) in [(PRESENCE_NORMAL, 0, 32.0), (PRESENCE_CROUCH, 1, 16.0)] {
            let lump = &mut lumps[LUMP_BBOXES];
            put_int(lump, presence);
            put_int(lump, flags);
            put_vec3(lump, [-15.0, -15.0, -24.0]);
            put_vec3(lump, [15.0, 15.0, maxz]);
        }
        for vertex in [
            [0.0, 10.0, 0.0],
            [0.0, -10.0, 0.0],
            [0.0, -10.0, 10.0],
            [0.0, 10.0, 10.0],
            [-10.0, -10.0, 0.0],
            [-10.0, 10.0, 0.0],
            [10.0, 10.0, 0.0],
            [10.0, -10.0, 0.0],
        ] {
            put_vec3(&mut lumps[LUMP_VERTEXES], vertex);
        }
        for (normal, dist, plane_type) in [
            ([1.0, 0.0, 0.0], 0.0, 0),
            ([-1.0, 0.0, 0.0], 0.0, 0),
            ([0.0, 1.0, 0.0], 0.0, 1),
            ([0.0, -1.0, 0.0], 0.0, 1),
            ([0.0, 0.0, 1.0], 0.0, 2),
            ([0.0, 0.0, -1.0], 0.0, 2),
        ] {
            let lump = &mut lumps[LUMP_PLANES];
            put_vec3(lump, normal);
            put_float(lump, dist);
            put_int(lump, plane_type);
        }
        for edge in [
            [0, 0],
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4],
        ] {
            put_int(&mut lumps[LUMP_EDGES], edge[0]);
            put_int(&mut lumps[LUMP_EDGES], edge[1]);
        }
        for edgenum in [1, 2, 3, 4, 5, 6, 7, 8] {
            put_int(&mut lumps[LUMP_EDGEINDEX], edgenum);
        }
        // Face 0 dummy, face 1 wall, face 2 ground.
        for face in [
            [0, 0, 0, 0, 0, 0],
            [0, FACE_SOLID, 4, 0, 1, 2],
            [4, FACE_GROUND, 4, 4, 1, 0],
        ] {
            for field in face {
                put_int(&mut lumps[LUMP_FACES], field);
            }
        }
        for facenum in [-1, 2, 1] {
            put_int(&mut lumps[LUMP_FACEINDEX], facenum);
        }
        for (areanum, numfaces, firstface, mins, maxs, center) in [
            (0, 0, 0, [0.0; 3], [0.0; 3], [0.0; 3]),
            (
                1,
                2,
                0,
                [0.0, 0.0, -24.0],
                [100.0, 100.0, 100.0],
                [50.0, 50.0, 0.0],
            ),
            (
                2,
                1,
                2,
                [-100.0, -100.0, -24.0],
                [0.0, 100.0, 100.0],
                [-50.0, 0.0, 0.0],
            ),
            (
                3,
                0,
                0,
                [150.0, -50.0, -24.0],
                [250.0, 50.0, 100.0],
                [200.0, 0.0, 0.0],
            ),
        ] {
            let lump = &mut lumps[LUMP_AREAS];
            put_int(lump, areanum);
            put_int(lump, numfaces);
            put_int(lump, firstface);
            put_vec3(lump, mins);
            put_vec3(lump, maxs);
            put_vec3(lump, center);
        }
        for settings in [
            [0, 0, 0, 0, 0, 0, 0],
            [
                0,
                AREA_GROUNDED,
                PRESENCE_NORMAL | PRESENCE_CROUCH,
                1,
                0,
                3,
                1,
            ],
            [0, AREA_GROUNDED, PRESENCE_CROUCH, 1, 1, 2, 4],
            [
                AREACONTENTS_WATER,
                AREA_GROUNDED | AREA_LIQUID,
                PRESENCE_NORMAL,
                1,
                2,
                1,
                6,
            ],
        ] {
            for field in settings {
                put_int(&mut lumps[LUMP_AREASETTINGS], field);
            }
        }
        for (areanum, start, end, traveltype, traveltime) in [
            (0, [0.0; 3], [0.0; 3], 0, 0u16),
            (2, [0.0, 10.0, 0.0], [-10.0, 10.0, 0.0], TRAVEL_WALK, 100),
            (
                3,
                [0.0, 0.0, 0.0],
                [200.0, 0.0, 0.0],
                TRAVEL_WALK | TRAVELFLAG_NOTTEAM1,
                20,
            ),
            (3, [0.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_ROCKETJUMP, 10),
            (1, [-10.0, 10.0, 0.0], [0.0, 10.0, 0.0], TRAVEL_WALK, 100),
            (3, [40.0, 0.0, 0.0], [200.0, 0.0, 0.0], TRAVEL_WALK, 50),
            (2, [200.0, 0.0, 0.0], [40.0, 0.0, 0.0], TRAVEL_WALK, 50),
        ] {
            let lump = &mut lumps[LUMP_REACHABILITY];
            put_int(lump, areanum);
            put_int(lump, 0);
            put_int(lump, 0);
            put_vec3(lump, start);
            put_vec3(lump, end);
            put_int(lump, traveltype);
            lump.extend_from_slice(&traveltime.to_le_bytes());
            lump.extend_from_slice(&[0, 0]);
        }
        for (planenum, children) in [(0, [0, 0]), (0, [2, -2]), (2, [-1, 0])] {
            let lump = &mut lumps[LUMP_NODES];
            put_int(lump, planenum);
            put_int(lump, children[0]);
            put_int(lump, children[1]);
        }
        for portal in [[0, 0, 0, 0, 0], [3, 1, 1, 2, 2]] {
            for field in portal {
                put_int(&mut lumps[LUMP_PORTALS], field);
            }
        }
        put_int(&mut lumps[LUMP_PORTALINDEX], 1);
        for cluster in [[0, 0, 0, 0], [3, 3, 1, 0]] {
            for field in cluster {
                put_int(&mut lumps[LUMP_CLUSTERS], field);
            }
        }

        let mut file = Vec::new();
        put_int(&mut file, IDENT);
        put_int(&mut file, version);
        put_int(&mut file, -12345);
        let mut offset = HEADER_LEN as i32;
        for lump in &lumps {
            put_int(&mut file, offset);
            put_int(&mut file, lump.len() as i32);
            offset += lump.len() as i32;
        }
        for lump in &lumps {
            file.extend_from_slice(lump);
        }
        if version == VERSION {
            for (i, byte) in file[8..HEADER_LEN].iter_mut().enumerate() {
                *byte ^= i.wrapping_mul(119) as u8;
            }
        }
        file
    }

    #[test]
    fn aas_parse_v5_exact() {
        let aas = Aas::parse(&synthetic(VERSION)).expect("synthetic v5");
        assert_eq!(aas.version, 5);
        assert_eq!(aas.bsp_checksum, -12345);
        assert_eq!(
            aas.lumps[LUMP_BBOXES],
            Lump {
                offset: 124,
                length: 64
            }
        );
        assert_eq!(aas.bboxes.len(), 2);
        assert_eq!(aas.vertexes.len(), 8);
        assert_eq!(aas.planes.len(), 6);
        assert_eq!(aas.edges.len(), 9);
        assert_eq!(aas.edge_index.len(), 8);
        assert_eq!(aas.faces.len(), 3);
        assert_eq!(aas.face_index, vec![-1, 2, 1]);
        assert_eq!(aas.areas.len(), 4);
        assert_eq!(aas.area_settings.len(), 4);
        assert_eq!(aas.reachability.len(), 7);
        assert_eq!(aas.nodes.len(), 3);
        assert_eq!(aas.portals.len(), 2);
        assert_eq!(aas.portal_index, vec![1]);
        assert_eq!(aas.clusters.len(), 2);
        assert_eq!(aas.bboxes[1].presencetype, PRESENCE_CROUCH);
        assert_eq!(aas.bboxes[1].maxs, [15.0, 15.0, 16.0]);
        assert_eq!(aas.planes[1].normal, [-1.0, 0.0, 0.0]);
        assert_eq!(aas.edges[2].v, [1, 2]);
        assert_eq!(aas.faces[1].frontarea, 1);
        assert_eq!(aas.faces[1].backarea, 2);
        assert_eq!(aas.areas[1].center, [50.0, 50.0, 0.0]);
        assert_eq!(aas.area_settings[3].contents, AREACONTENTS_WATER);
        assert_eq!(aas.area_settings[3].clusterareanum, 2);
        assert_eq!(
            aas.reachability[2].traveltype,
            TRAVEL_WALK | TRAVELFLAG_NOTTEAM1
        );
        assert_eq!(aas.reachability[2].traveltime, 20);
        assert_eq!(aas.reachability[1].start, [0.0, 10.0, 0.0]);
        assert_eq!(aas.nodes[1].children, [2, -2]);
        assert_eq!(aas.portals[1].areanum, 3);
        assert_eq!(aas.clusters[1].numreachabilityareas, 3);
    }

    #[test]
    fn aas_parse_v4_plain_header() {
        let v5 = Aas::parse(&synthetic(VERSION)).expect("v5");
        let v4 = Aas::parse(&synthetic(VERSION_OLD)).expect("v4");
        assert_eq!(v4.version, 4);
        assert_eq!(v4.bsp_checksum, v5.bsp_checksum);
        assert_eq!(v4.lumps, v5.lumps);
        assert_eq!(v4.areas, v5.areas);
        assert_eq!(v4.reachability, v5.reachability);
    }

    #[test]
    fn aas_parse_errors_and_checksum_gate() {
        assert_eq!(Aas::parse(&[0u8; 10]), Err(Error::TooShort));
        let mut bad = synthetic(VERSION);
        bad[0] = b'X';
        assert_eq!(
            Aas::parse(&bad),
            Err(Error::BadIdent(IDENT & !0xff | i32::from(b'X')))
        );
        let mut bad = synthetic(VERSION);
        bad[4..8].copy_from_slice(&6i32.to_le_bytes());
        assert_eq!(Aas::parse(&bad), Err(Error::BadVersion(6)));
        // Lump length leaving the file (patch the plain v4 header).
        let mut bad = synthetic(VERSION_OLD);
        bad[16..20].copy_from_slice(&999_999i32.to_le_bytes());
        assert_eq!(
            Aas::parse(&bad),
            Err(Error::LumpOutOfBounds { lump: LUMP_BBOXES })
        );
        // A trailing partial record is truncated, as in C.
        let mut partial = synthetic(VERSION_OLD);
        let vertex_length_at = 12 + LUMP_VERTEXES * 8 + 4;
        let length = i32::from_le_bytes(
            partial[vertex_length_at..vertex_length_at + 4]
                .try_into()
                .unwrap(),
        );
        partial[vertex_length_at..vertex_length_at + 4]
            .copy_from_slice(&(length + 1).to_le_bytes());
        assert_eq!(Aas::parse(&partial).expect("partial").vertexes.len(), 8);

        assert!(Aas::parse_checked(&synthetic(VERSION), -12345).is_ok());
        assert_eq!(
            Aas::parse_checked(&synthetic(VERSION), 777),
            Err(Error::BspChecksumMismatch {
                expected: 777,
                actual: -12345
            })
        );
        let aas = Aas::parse(&synthetic(VERSION)).expect("v5");
        assert_eq!(aas.validate_bsp_checksum(-12345), Ok(()));
        assert!(aas.validate_bsp_checksum(0).is_err());
    }

    #[test]
    fn aas_point_and_area_queries() {
        let aas = Aas::parse(&synthetic(VERSION)).expect("v5");
        assert_eq!(aas.point_area([1.0, 1.0, 0.0]), 1);
        assert_eq!(aas.point_area([-1.0, -5.0, 0.0]), 2);
        assert_eq!(aas.point_area([1.0, -1.0, 0.0]), 0);
        // Exactly on a plane: back child.
        assert_eq!(aas.point_area([0.0, 1.0, 0.0]), 2);
        assert_eq!(aas.point_area([1.0, 0.0, 0.0]), 0);
        assert_eq!(
            aas.point_presence_type([1.0, 1.0, 0.0]),
            PRESENCE_NORMAL | PRESENCE_CROUCH
        );
        assert_eq!(aas.point_presence_type([-1.0, 1.0, 0.0]), PRESENCE_CROUCH);
        assert_eq!(aas.point_presence_type([1.0, -1.0, 0.0]), PRESENCE_NONE);

        let info = aas.area_info(3).expect("area 3 info");
        assert_eq!(info.contents, AREACONTENTS_WATER);
        assert_eq!(info.flags, AREA_GROUNDED | AREA_LIQUID);
        assert_eq!(info.center, [200.0, 0.0, 0.0]);
        assert_eq!(aas.area_info(0), None);
        assert_eq!(aas.area_info(99), None);
        assert_eq!(aas.area_center(1), Some([50.0, 50.0, 0.0]));
        assert_eq!(
            aas.area_bounds(1),
            Some(([0.0, 0.0, -24.0], [100.0, 100.0, 100.0]))
        );
        assert_eq!(aas.area_contents(3), Some(AREACONTENTS_WATER));
        assert_eq!(aas.area_flags(2), Some(AREA_GROUNDED));
        assert_eq!(aas.area_cluster(1), 1);
        assert_eq!(aas.area_cluster(0), 0);
        assert_eq!(aas.area_presence_type(2), PRESENCE_CROUCH);
        assert_eq!(aas.area_presence_type(-1), 0);

        assert_eq!(aas.area_face_index(1), [-1, 2]);
        let faces: Vec<i32> = aas.area_faces(1).map(|(signed, _)| signed).collect();
        assert_eq!(faces, vec![-1, 2]);
        let edges: Vec<i32> = aas.face_edges(1).map(|(signed, _)| signed).collect();
        assert_eq!(edges, vec![1, 2, 3, 4]);
        assert_eq!(
            aas.edge_vertexes(2),
            Some(([0.0, -10.0, 0.0], [0.0, -10.0, 10.0]))
        );
        assert_eq!(
            aas.edge_vertexes(-2),
            Some(([0.0, -10.0, 10.0], [0.0, -10.0, 0.0]))
        );
        assert_eq!(aas.face_vertexes(2).len(), 4);
        assert_eq!(aas.face_vertexes(2)[0], [-10.0, -10.0, 0.0]);
        assert_eq!(aas.face_plane(1), Some(([1.0, 0.0, 0.0], 0.0)));
        assert_eq!(aas.area_reachabilities(1).len(), 3);
        assert_eq!(aas.area_reachabilities(1)[0].areanum, 2);
        assert_eq!(aas.area_reachabilities(99).len(), 0);
        assert_eq!(aas.cluster_portals(1), [1]);

        assert_eq!(Aas::presence_bbox(PRESENCE_NORMAL).1, [15.0, 15.0, 32.0]);
        assert_eq!(Aas::presence_bbox(PRESENCE_CROUCH).1, [15.0, 15.0, 8.0]);
        assert_eq!(Aas::presence_bbox(PRESENCE_NONE).1, [15.0, 15.0, 8.0]);
        assert_eq!(
            Aas::box_origin_distance_from_plane(
                [1.0, 0.0, 0.0],
                [-15.0, -15.0, -24.0],
                [15.0, 15.0, 32.0],
                0,
            ),
            15.0
        );
        assert_eq!(
            Aas::box_origin_distance_from_plane(
                [1.0, 0.0, 0.0],
                [-15.0, -15.0, -24.0],
                [15.0, 15.0, 32.0],
                1,
            ),
            -15.0
        );
        let plane = aas.plane(0).expect("plane 0");
        assert_eq!(aas.box_on_plane_side([-5.0; 3], [5.0; 3], plane), 3);
        assert_eq!(aas.box_on_plane_side([1.0; 3], [5.0; 3], plane), 1);
        assert_eq!(aas.box_on_plane_side([-5.0; 3], [-1.0; 3], plane), 2);
        assert_eq!(aas.bbox_areas([-5.0; 3], [5.0; 3], 16), vec![1, 2]);
        assert_eq!(aas.bbox_areas([-5.0; 3], [5.0; 3], 1), vec![1]);
        assert_eq!(
            aas.bbox_areas([1.0, 1.0, 0.0], [5.0, 5.0, 5.0], 16),
            vec![1]
        );

        assert!(aas.point_inside_face(1, [0.0, 0.0, 5.0], 0.01));
        assert!(!aas.point_inside_face(1, [0.0, 20.0, 5.0], 0.01));
        assert_eq!(aas.area_ground_face(1, [0.0, 0.0, 5.0]), Some(2));
        assert_eq!(aas.area_ground_face(1, [50.0, 50.0, 5.0]), None);
    }

    #[test]
    fn aas_trace_queries() {
        let aas = Aas::parse(&synthetic(VERSION)).expect("v5");
        // Into the crouch-only area with normal presence: blocked
        // at the x=0 plane, nudged and backed off per C.
        let trace = aas.trace_client_bbox([10.0, 10.0, 0.0], [-10.0, 10.0, 0.0], PRESENCE_NORMAL);
        assert!(!trace.startsolid);
        assert_eq!(trace.fraction, 0.49375);
        assert_eq!(trace.endpos, [0.25, 10.0, 0.0]);
        assert_eq!(trace.lastarea, 1);
        assert_eq!(trace.area, 2);
        assert_eq!(trace.planenum, 0);
        assert_eq!(trace.ent, 0);
        assert_eq!(aas.trace_end_face(&trace), Some(1));
        // Crouch presence is admitted.
        let trace = aas.trace_client_bbox([10.0, 10.0, 0.0], [-10.0, 10.0, 0.0], PRESENCE_CROUCH);
        assert_eq!(trace.fraction, 1.0);
        assert_eq!(trace.endpos, [-10.0, 10.0, 0.0]);
        assert_eq!(trace.lastarea, 2);
        assert_eq!(trace.area, 0);
        // Into solid (x>0, y<0).
        let trace = aas.trace_client_bbox([10.0, 10.0, 0.0], [10.0, -10.0, 0.0], PRESENCE_NORMAL);
        assert!(!trace.startsolid);
        assert_eq!(trace.fraction, 0.49375);
        assert_eq!(trace.endpos, [10.0, 0.25, 0.0]);
        assert_eq!(trace.area, 0);
        assert_eq!(trace.planenum, 2);
        assert_eq!(trace.lastarea, 1);
        // Starting in the crouch-only area with normal presence.
        let trace = aas.trace_client_bbox([-10.0, 10.0, 0.0], [10.0, 10.0, 0.0], PRESENCE_NORMAL);
        assert!(trace.startsolid);
        assert_eq!(trace.fraction, 0.0);
        assert_eq!(trace.endpos, [-10.0, 10.0, 0.0]);
        assert_eq!(trace.area, 2);
        assert_eq!(aas.trace_end_face(&trace), None);
        // Clear trace inside one area.
        let trace = aas.trace_client_bbox([10.0, 10.0, 0.0], [20.0, 20.0, 0.0], PRESENCE_NORMAL);
        assert_eq!(trace.fraction, 1.0);
        assert_eq!(trace.lastarea, 1);

        assert_eq!(
            aas.trace_areas([10.0, 10.0, 0.0], [-10.0, 10.0, 0.0], 16),
            vec![(1, [10.0, 10.0, 0.0]), (2, [0.0, 10.0, 0.0])]
        );
        assert_eq!(
            aas.trace_areas([10.0, 10.0, 0.0], [-10.0, 10.0, 0.0], 1)
                .len(),
            1
        );
        assert_eq!(
            aas.trace_areas([10.0, 10.0, 0.0], [10.0, -10.0, 0.0], 16),
            vec![(1, [10.0, 10.0, 0.0])]
        );
    }
}
