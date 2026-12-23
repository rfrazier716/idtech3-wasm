//! Snapshot selection, called by `engine/code/server/sv_snapshot.c`
//! (`SV_BuildClientSnapshot`): which linked entities a client is sent and
//! the area mask it gets. C gathers the linked entities into
//! `idt3_sv_candidate_t` (`sv_snapshot_rust.h`) and raises any `Com_Error`
//! after Rust returns a negative code.
use alloc::boxed::Box;
use alloc::vec::Vec;

use collision::Vec3;
use server::{Audience, Entity, Footprint, Picker, Portal, Refusal, Viewer};

use crate::collision::World;

const SVF_NOCLIENT: i32 = 0x0001;
const SVF_CLIENTMASK: i32 = 0x0002;
const SVF_BROADCAST: i32 = 0x0020;
const SVF_PORTAL: i32 = 0x0040;
const SVF_SINGLECLIENT: i32 = 0x0100;
const SVF_NOTSINGLECLIENT: i32 = 0x0800;

/// `idt3_sv_candidate_t`
#[repr(C)]
pub struct Candidate {
    number: i32,
    sv_flags: i32,
    single_client: i32,
    origin: [f32; 3],
    origin2: [f32; 3],
    generic1: i32,
    areas: [i32; 2],
    num_clusters: i32,
    clusters: [i32; server::LISTED_CLUSTERS],
    last_cluster: i32,
}

impl Candidate {
    fn entity(&self) -> Entity {
        let has = |flag: i32| self.sv_flags & flag != 0;
        Entity {
            number: u16::try_from(self.number).unwrap_or(u16::MAX),
            hidden: has(SVF_NOCLIENT),
            broadcast: has(SVF_BROADCAST),
            audience: Audience {
                only: has(SVF_SINGLECLIENT),
                all_but: has(SVF_NOTSINGLECLIENT),
                mask: has(SVF_CLIENTMASK),
                value: self.single_client,
            },
            footprint: Footprint {
                areas: self.areas,
                clusters: self.clusters,
                cluster_count: usize::try_from(self.num_clusters).unwrap_or(0),
                last_cluster: self.last_cluster,
            },
            portal: has(SVF_PORTAL).then_some(Portal {
                at: Vec3(self.origin),
                camera: Vec3(self.origin2),
                range: self.generic1,
            }),
        }
    }
}

/// C owns it for the process lifetime: the chooser and its buffers.
pub struct Chooser {
    picker: Picker,
    entities: Vec<Entity>,
}

#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_chooser_new() -> *mut Chooser {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHOOSER_NEW);
    Box::into_raw(Box::new(Chooser {
        picker: Picker::new(),
        entities: Vec::new(),
    }))
}

/// Chooses a snapshot: writes up to `limit` entity numbers, ascending, to
/// `numbers` and returns how many; `-1` for a client mask met by a client
/// numbered 32 or more, `-2` for an area the map lacks, `-3` for no map.
/// `mask` (`mask_length` bytes) gets the inverted area bits.
///
/// # Safety
/// `world` came from `idt3_rs_cm_new` and `chooser` from
/// `idt3_rs_sv_chooser_new`; `eye` is readable for 3 floats; `candidates`
/// for `count` entries; `numbers` writable for `limit` ints; `mask` for
/// `mask_length` bytes; `area_bytes` and `point_lookups` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_choose(
    world: *const World,
    chooser: *mut Chooser,
    eye: *const f32,
    client: i32,
    no_areas: i32,
    candidates: *const Candidate,
    count: i32,
    limit: i32,
    numbers: *mut i32,
    mask: *mut u8,
    mask_length: i32,
    area_bytes: *mut i32,
    point_lookups: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_CHOOSE);
    let (world, chooser) = unsafe { (&*world, &mut *chooser) };
    let eye = Vec3(unsafe { [*eye, *eye.add(1), *eye.add(2)] });
    let count = usize::try_from(count).unwrap_or(0);
    let candidates: &[Candidate] = if count == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(candidates, count) }
    };
    let limit = usize::try_from(limit).unwrap_or(0);
    let mask =
        unsafe { core::slice::from_raw_parts_mut(mask, usize::try_from(mask_length).unwrap_or(0)) };

    chooser.entities.clear();
    chooser
        .entities
        .extend(candidates.iter().map(Candidate::entity));
    let viewer = Viewer { eye, client };
    match chooser.picker.pick(
        &world.space,
        no_areas != 0,
        viewer,
        &chooser.entities,
        limit,
        mask,
    ) {
        Ok(picked) => {
            unsafe {
                *area_bytes = picked.area_bytes as i32;
                *point_lookups = picked.point_lookups as i32;
                for (i, &n) in picked.numbers.iter().enumerate() {
                    *numbers.add(i) = i32::from(n);
                }
            }
            picked.numbers.len() as i32
        }
        Err(Refusal::MaskedClientOver31) => -1,
        Err(Refusal::AreaOutOfRange) => -2,
        Err(Refusal::BadLeaf) => -3,
    }
}

/// `idt3_sv_line_t`
#[repr(C)]
pub struct CLine {
    rate: i32,
    max_rate: i32,
    min_rate: i32,
    timescale: f32,
    ipv6: i32,
}

/// `idt3_sv_turn_t`
#[repr(C)]
pub struct CTurn {
    since_snapshot: i32,
    interval: i32,
    timescale: f32,
    downloading: i32,
    backlog: i32,
    unmetered: i32,
}

/// Which way a connected client's turn goes: 0 skip, 1 skip and mark
/// rate-delayed, 2 send, 3 ask the line first (`idt3_rs_sv_wait`).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_turn(turn: &CTurn) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_TURN);
    let client = server::Client {
        since_snapshot: turn.since_snapshot,
        interval: turn.interval,
        timescale: turn.timescale,
        downloading: turn.downloading != 0,
        backlog: turn.backlog != 0,
        unmetered: turn.unmetered != 0,
    };
    match client.turn() {
        server::Turn::Skip => 0,
        server::Turn::Delayed => 1,
        server::Turn::Send => 2,
        server::Turn::Meter => 3,
    }
}

/// Milliseconds until a client's line can take another message (SV_RateMsec).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_wait(line: &CLine, last_size: i32, since_sent: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_WAIT);
    server::Line {
        rate: line.rate,
        max_rate: line.max_rate,
        min_rate: line.min_rate,
        timescale: line.timescale,
        ipv6: line.ipv6 != 0,
    }
    .wait(last_size, since_sent)
}

/// `idt3_sv_frame_t`: one of a client's frames.
#[repr(C)]
pub struct CFrame {
    player: *const abi::PlayerState,
    first_entity: i32,
    num_entities: i32,
}

/// `idt3_sv_report_t`: everything the snapshot message says besides the
/// codec state.
#[repr(C)]
pub struct CReport {
    acknowledged: i32,
    sequence: i32,
    active: i32,
    rate_delayed: i32,
    time: i32,
    old_server_time: i32,
    server_flags: i32,
    padding: i32,
    area_bytes: i32,
    areas: *const u8,
    ring: *const abi::EntityState,
    ring_size: i32,
    stored: i32,
    baselines: *const u8,
    baseline_stride: i32,
    now: CFrame,
    acknowledged_frame: CFrame,
}

/// Writes a client's snapshot message body (from `svc_snapshot` through the
/// padding). Returns 0, or 1 when the acknowledged frame was too old and 2
/// when its entities were overwritten (C prints both); -1 for an entity
/// number that cannot be sent, put in `bad_number`.
///
/// # Safety
/// `msg` is a valid message; every pointer in `report` is readable for what
/// its counts say (`areas` for `area_bytes` up to 32, `ring` for
/// `ring_size` states, `baselines` for 1024 strides, `acknowledged_frame`'s
/// player only if the basis is used); `bad_number` is writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_report(
    msg: *mut crate::message::Message,
    report: &CReport,
    bad_number: *mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_REPORT);
    let r = report;
    let ring = server::Ring {
        states: unsafe { core::slice::from_raw_parts(r.ring, r.ring_size.max(1) as usize) },
        stored: r.stored,
    };
    let areas = unsafe { core::slice::from_raw_parts(r.areas, r.area_bytes.clamp(0, 32) as usize) };
    let header = server::Header {
        time: r.time.wrapping_add(r.old_server_time),
        server_flags: r.server_flags as u32,
        areas,
        padding: r.padding,
    };
    let client = server::Recipient {
        acknowledged: r.acknowledged,
        sequence: r.sequence,
        active: r.active != 0,
        rate_delayed: r.rate_delayed != 0,
    };
    let frame = |f: &CFrame| server::Frame {
        player: unsafe { &*f.player },
        entities: server::Span {
            first: f.first_entity,
            count: f.num_entities,
        },
    };
    let (baselines, stride) = (r.baselines, r.baseline_stride as usize);
    let baseline = |n: abi::EntityNum| unsafe {
        &*(baselines.add(n.get() as usize * stride) as *const abi::EntityState)
    };
    let mut result = Ok(server::Basis::Nothing);
    unsafe {
        (*msg).write(|out| {
            result = server::write_snapshot(
                out,
                &client,
                &header,
                &ring,
                frame(&r.now),
                frame(&r.acknowledged_frame),
                baseline,
            )
        })
    };
    match result {
        Ok(server::Basis::TooOld) => 1,
        Ok(server::Basis::Overwritten) => 2,
        Ok(_) => 0,
        Err(server::BadNumber(n)) => {
            unsafe { *bad_number = n };
            -1
        }
    }
}

/// `idt3_sv_round_t`: when a snapshot went out and when it was acknowledged.
#[repr(C)]
pub struct CRound {
    sent: i32,
    acked: i32,
}

/// The ping to show for a seat (SV_CalcPings). `who`: 0 away, 1 bot, 2 person.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_ping(who: i32, rounds: *const CRound, count: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PING);
    let who = match who {
        0 => server::Occupant::Away,
        1 => server::Occupant::Bot,
        _ => server::Occupant::Person,
    };
    let rounds: alloc::vec::Vec<server::Round> = if rounds.is_null() {
        alloc::vec::Vec::new()
    } else {
        // SAFETY: C passes `count` rounds it owns for the call.
        unsafe { core::slice::from_raw_parts(rounds, usize::try_from(count).unwrap_or(0)) }
            .iter()
            .map(|r| server::Round {
                sent: r.sent,
                acked: r.acked,
            })
            .collect()
    };
    server::ping(who, &rounds)
}

/// One seat's silence this frame (SV_CheckTimeouts). `seat`: 0 free,
/// 1 zombie, 2 joined. Updates `last_heard` and `strikes`; returns 0 keep,
/// 1 free the zombie, 2 drop for timing out.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_silence(
    seat: i32,
    now: i32,
    timeout: i32,
    zombie: i32,
    last_heard: &mut i32,
    strikes: &mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SILENCE);
    let seat = match seat {
        0 => server::Seat::Free,
        1 => server::Seat::Zombie,
        _ => server::Seat::Joined,
    };
    let mut silence = server::Silence {
        last_heard: *last_heard,
        strikes: *strikes,
    };
    let verdict = silence.judge(seat, now, timeout, zombie);
    *last_heard = silence.last_heard;
    *strikes = silence.strikes;
    match verdict {
        server::Verdict::Keep => 0,
        server::Verdict::Free => 1,
        server::Verdict::Drop => 2,
    }
}

/// Whether a connectionless request is refused (SVC_RateLimit). Updates the
/// bucket in place; returns 1 when refused.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_flood(
    last_time: &mut i32,
    held: &mut i8,
    now: i32,
    burst: i32,
    period: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_FLOOD);
    let mut bucket = server::Bucket {
        last_time: *last_time,
        held: *held,
    };
    let refused = bucket.refuses(now, burst, period);
    *last_time = bucket.last_time;
    *held = bucket.held;
    i32::from(refused)
}
