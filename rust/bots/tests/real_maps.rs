//! Real-map AAS and routing tests against the harness pack.
//!
//! These live outside `src/` because they need `std` (file I/O and
//! the pack zip reader below), while the `bots` crate itself is
//! `no_std`. The pack is never committed; the ignored tests read
//! `dist/baseoa/harness.pk3` (or `$AAS_HARNESS_PK3`).

use bots::aas::{Aas, PRESENCE_NORMAL, TRAVEL_WALKOFFLEDGE, VERSION};
use bots::route::{Route, Router, TFL_DEFAULT, travel_flag_for_type};

/// Harness-pack access: extract one `.aas` entry by name.
fn harness_aas_bytes(name: &str) -> Vec<u8> {
    let path = std::env::var("AAS_HARNESS_PK3").unwrap_or_else(|_| {
        format!(
            "{}/../../dist/baseoa/harness.pk3",
            env!("CARGO_MANIFEST_DIR")
        )
    });
    let pack = std::fs::read(&path).unwrap_or_else(|error| panic!("harness pack {path}: {error}"));
    unzip(&pack, name).unwrap_or_else(|| panic!("{name} not in {path}"))
}

fn u16le(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize
}

fn u32le(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

/// Minimal zip reader: central directory, stored or deflated.
fn unzip(pack: &[u8], wanted: &str) -> Option<Vec<u8>> {
    let eocd = (0..pack.len().saturating_sub(21))
        .rev()
        .find(|&at| pack[at..at + 4] == *b"PK\x05\x06")?;
    let mut at = u32le(pack, eocd + 16);
    loop {
        if pack.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let method = u16le(pack, at + 10);
        let compressed_len = u32le(pack, at + 20);
        let name_len = u16le(pack, at + 28);
        let extra_len = u16le(pack, at + 30);
        let comment_len = u16le(pack, at + 32);
        let local = u32le(pack, at + 42);
        let name = core::str::from_utf8(pack.get(at + 46..at + 46 + name_len)?).ok()?;
        if name == wanted {
            let data = local + 30 + u16le(pack, local + 26) + u16le(pack, local + 28);
            let compressed = pack.get(data..data + compressed_len)?;
            return match method {
                0 => Some(compressed.to_vec()),
                8 => inflate(compressed),
                _ => None,
            };
        }
        at += 46 + name_len + extra_len + comment_len;
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn take(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u32;
        for i in 0..count {
            let byte = *self.bytes.get(self.pos / 8)?;
            value |= u32::from((byte >> (self.pos % 8)) & 1) << i;
            self.pos += 1;
        }
        Some(value)
    }
}

/// Canonical Huffman decoder over code lengths.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Huffman {
        let mut counts = [0u16; 16];
        for &length in lengths {
            counts[length as usize] += 1;
        }
        counts[0] = 0;
        let mut offsets = [0u16; 16];
        for i in 1..15 {
            offsets[i + 1] = offsets[i] + counts[i];
        }
        let mut symbols = vec![0u16; lengths.iter().filter(|&&l| l != 0).count()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[offsets[length as usize] as usize] = symbol as u16;
                offsets[length as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }

    fn decode(&self, bits: &mut Bits) -> Option<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= bits.take(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - first < count {
                return self.symbols.get((index + (code - first)) as usize).copied();
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        None
    }
}

/// Raw DEFLATE (RFC 1951), enough for pk3 entries.
fn inflate(bytes: &[u8]) -> Option<Vec<u8>> {
    const LENGTH_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LENGTH_EXTRA: [usize; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [usize; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    let mut bits = Bits { bytes, pos: 0 };
    let mut out: Vec<u8> = Vec::new();
    loop {
        let final_block = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => {
                bits.pos = bits.pos.div_ceil(8) * 8;
                let len = u16le(bytes, bits.pos / 8);
                bits.pos += 32;
                out.extend_from_slice(bytes.get(bits.pos / 8..bits.pos / 8 + len)?);
                bits.pos += len * 8;
            }
            block_type @ (1 | 2) => {
                let (literal, distance) = if block_type == 1 {
                    let mut lengths = [8u8; 288];
                    lengths[144..256].fill(9);
                    lengths[256..280].fill(7);
                    (Huffman::new(&lengths), Huffman::new(&[5u8; 30]))
                } else {
                    let lit_count = bits.take(5)? as usize + 257;
                    let dist_count = bits.take(5)? as usize + 1;
                    let code_count = bits.take(4)? as usize + 4;
                    const ORDER: [usize; 19] = [
                        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
                    ];
                    let mut code_lengths = [0u8; 19];
                    for &slot in ORDER.iter().take(code_count) {
                        code_lengths[slot] = bits.take(3)? as u8;
                    }
                    let code = Huffman::new(&code_lengths);
                    let mut lengths = vec![0u8; lit_count + dist_count];
                    let mut i = 0;
                    while i < lengths.len() {
                        match code.decode(&mut bits)? {
                            symbol @ 0..=15 => {
                                lengths[i] = symbol as u8;
                                i += 1;
                            }
                            16 => {
                                let repeat = bits.take(2)? as usize + 3;
                                let previous = *lengths.get(i.checked_sub(1)?)?;
                                for _ in 0..repeat {
                                    *lengths.get_mut(i)? = previous;
                                    i += 1;
                                }
                            }
                            17 => i += bits.take(3)? as usize + 3,
                            18 => i += bits.take(7)? as usize + 11,
                            _ => return None,
                        }
                    }
                    if i != lengths.len() {
                        return None;
                    }
                    (
                        Huffman::new(&lengths[..lit_count]),
                        Huffman::new(&lengths[lit_count..]),
                    )
                };
                loop {
                    match literal.decode(&mut bits)? {
                        symbol @ 0..=255 => out.push(symbol as u8),
                        256 => break,
                        symbol @ 257..=285 => {
                            let slot = (symbol - 257) as usize;
                            let length =
                                LENGTH_BASE[slot] + bits.take(LENGTH_EXTRA[slot])? as usize;
                            let dist_symbol = distance.decode(&mut bits)? as usize;
                            if dist_symbol >= 30 {
                                return None;
                            }
                            let dist = DIST_BASE[dist_symbol]
                                + bits.take(DIST_EXTRA[dist_symbol])? as usize;
                            if dist > out.len() {
                                return None;
                            }
                            for _ in 0..length {
                                let byte = out[out.len() - dist];
                                out.push(byte);
                            }
                        }
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
        if final_block {
            return Some(out);
        }
    }
}

/// Real harness maps: exact lump counts and BSP checksums.
/// Counts are `[bboxes, vertexes, planes, edges, edgeindex,
/// faces, faceindex, areas, settings, reachability, nodes,
/// portals, portalindex, clusters]`; the optimized files strip
/// vertexes/edges/faces to the dummy record.
#[test]
#[ignore = "needs dist/baseoa/harness.pk3"]
fn aas_real_harness_maps() {
    for (name, checksum, counts) in [
        (
            "maps/aggressor.aas",
            -412_133_527,
            [2, 0, 1990, 1, 0, 1, 0, 894, 894, 775, 3954, 3, 4, 4],
        ),
        (
            "maps/oa_shouse.aas",
            -1_963_696_468,
            [2, 0, 6204, 1, 0, 1, 0, 3858, 3858, 10238, 15921, 6, 10, 6],
        ),
        (
            "maps/oa_ctf2.aas",
            -967_542_298,
            [2, 0, 11016, 1, 0, 1, 0, 9600, 9600, 4208, 23007, 1, 0, 50],
        ),
    ] {
        let bytes = harness_aas_bytes(name);
        let aas = Aas::parse_checked(&bytes, checksum).expect(name);
        assert_eq!(aas.version, VERSION, "{name}");
        let actual = [
            aas.bboxes.len(),
            aas.vertexes.len(),
            aas.planes.len(),
            aas.edges.len(),
            aas.edge_index.len(),
            aas.faces.len(),
            aas.face_index.len(),
            aas.areas.len(),
            aas.area_settings.len(),
            aas.reachability.len(),
            aas.nodes.len(),
            aas.portals.len(),
            aas.portal_index.len(),
            aas.clusters.len(),
        ];
        assert_eq!(actual, counts, "{name}");
        assert_eq!(aas.bboxes[0].presencetype, PRESENCE_NORMAL, "{name}");
        assert_eq!(aas.bboxes[1].maxs, [15.0, 15.0, 16.0], "{name}");
        assert!(aas.validate_bsp_checksum(checksum + 1).is_err(), "{name}");
    }
    let aggressor = Aas::parse(&harness_aas_bytes("maps/aggressor.aas")).expect("aggressor");
    assert_eq!(aggressor.reachability[1].areanum, 782);
    assert_eq!(aggressor.reachability[1].traveltype, TRAVEL_WALKOFFLEDGE);
    assert_eq!(aggressor.reachability[1].traveltime, 392);
    assert_eq!(aggressor.clusters[1].numreachabilityareas, 193);
    assert_eq!(aggressor.portals[1].areanum, 847);
}

/// Real harness maps: exact travel times (cross-checked
/// against an independent transcription of `be_aas_route.c`),
/// plus a direct-reachability bound sanity sweep.
#[test]
#[ignore = "needs dist/baseoa/harness.pk3"]
fn route_real_harness_maps() {
    // (map, start, goal, travel_time, reach_num) with no origin;
    // travel_time 0 means unreachable.
    for (name, start, goal, travel_time, reach_num) in [
        ("maps/aggressor.aas", 6, 893, 382, 2),
        ("maps/aggressor.aas", 893, 6, 774, 773),
        ("maps/aggressor.aas", 6, 856, 1013, 0),
        ("maps/aggressor.aas", 847, 867, 29, 673),
        ("maps/oa_shouse.aas", 2, 3855, 1752, 2),
        ("maps/oa_shouse.aas", 2, 740, 876, 0),
        ("maps/oa_shouse.aas", 1502, 3855, 972, 0),
        ("maps/oa_shouse.aas", 1939, 2944, 0, 0),
        ("maps/oa_ctf2.aas", 4, 9387, 1895, 1),
        ("maps/oa_ctf2.aas", 9387, 4, 0, 0),
        // oa_ctf2 has no cluster portals: cross-cluster fails.
        ("maps/oa_ctf2.aas", 4, 172, 0, 0),
    ] {
        let aas = Aas::parse(&harness_aas_bytes(name)).expect(name);
        let mut router = Router::new(&aas);
        let expected = (travel_time != 0).then_some(Route {
            travel_time,
            reach_num,
        });
        assert_eq!(
            router.route_to_goal_area(start, None, goal, TFL_DEFAULT),
            expected,
            "{name} {start}->{goal}"
        );
    }
    let aggressor = Aas::parse(&harness_aas_bytes("maps/aggressor.aas")).expect("aggressor");
    let mut router = Router::new(&aggressor);
    assert_eq!(router.portal_max_travel_time(1), 134);
    assert_eq!(router.portal_max_travel_time(2), 28);
    let center = aggressor.areas[6].center;
    assert_eq!(
        router.route_to_goal_area(6, Some(center), 893, TFL_DEFAULT),
        Some(Route {
            travel_time: 404,
            reach_num: 2
        })
    );
    assert_eq!(
        router.route_to_goal_area(6, Some(center), 856, TFL_DEFAULT),
        Some(Route {
            travel_time: 1035,
            reach_num: 2
        })
    );
    for name in [
        "maps/aggressor.aas",
        "maps/oa_shouse.aas",
        "maps/oa_ctf2.aas",
    ] {
        let aas = Aas::parse(&harness_aas_bytes(name)).expect(name);
        let mut router = Router::new(&aas);
        // First area with a walk reachability to another area
        // that itself has reachabilities.
        let mut checked = 0;
        for areanum in 1..aas.areas.len() as i32 {
            for reach in aas.area_reachabilities(areanum) {
                if travel_flag_for_type(reach.traveltype) & !TFL_DEFAULT != 0 {
                    continue;
                }
                let goal = reach.areanum;
                if goal <= 0 || aas.area_reachabilities(goal).is_empty() {
                    continue;
                }
                let route = router.route_to_goal_area(areanum, None, goal, TFL_DEFAULT);
                if let Some(route) = route {
                    assert!(route.travel_time >= 1, "{name} {areanum}->{goal}");
                    assert!(
                        route.travel_time <= 1 + i32::from(reach.traveltime)
                            || route.reach_num == 0,
                        "{name} {areanum}->{goal}: {} vs direct {}",
                        route.travel_time,
                        reach.traveltime
                    );
                    checked += 1;
                }
                break;
            }
            if checked >= 8 {
                break;
            }
        }
        assert!(checked > 0, "{name}: no routable direct reachability found");
    }
}
