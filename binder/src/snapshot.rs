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

/// `idt3_sv_packet_t` (`sv_client.c`): the head of a client packet and what
/// the server knows to judge it.
#[repr(C)]
pub struct CPacket {
    server_id: i32,
    message_ack: i32,
    reliable_ack: i32,
    reliable_sequence: i32,
    downloading: i32,
    last_command: *const core::ffi::c_char,
    active: i32,
    gamestate_message: i32,
    awaiting_gamestate_ack: i32,
    current_id: i32,
    restarted_id: i32,
}

/// Whether a client packet is read on (header checks of
/// SV_ExecuteClientMessage). Returns 0 bad message ack, 1 bad reliable ack,
/// 2 late (pre map_restart), 3 resend the gamestate, 4 stale, 5 current,
/// 6 current and the gamestate is acknowledged.
///
/// # Safety
/// `packet` is readable; its `last_command` is a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_packet(packet: *const CPacket) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_PACKET);
    let p = unsafe { &*packet };
    let last_command = unsafe { core::ffi::CStr::from_ptr(p.last_command) }.to_bytes();
    let judged = server::Packet {
        server_id: p.server_id,
        message_ack: p.message_ack,
        reliable_ack: p.reliable_ack,
        reliable_sent: p.reliable_sequence,
        downloading: p.downloading != 0,
        last_command,
        active: p.active != 0,
        gamestate_message: p.gamestate_message,
        awaiting_gamestate_ack: p.awaiting_gamestate_ack != 0,
    }
    .judge(server::Generation {
        current: p.current_id,
        restarted: p.restarted_id,
    });
    match judged {
        server::Intake::BadMessageAck => 0,
        server::Intake::BadReliableAck => 1,
        server::Intake::Late => 2,
        server::Intake::Resend => 3,
        server::Intake::Stale => 4,
        server::Intake::Current {
            gamestate_acked: false,
        } => 5,
        server::Intake::Current {
            gamestate_acked: true,
        } => 6,
    }
}

/// What becomes of reliable client command `number` (SV_ClientCommand).
/// `guard` bits: 1 listen server, 2 client active, 4 sv_floodProtect.
/// Returns 0 already run, 1 lost (`reported` set to the count to print),
/// 2 run, 3 run unheeded. Updates `quiet_until` when it runs.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_command(
    last_run: i32,
    number: i32,
    now: i32,
    guard: i32,
    quiet_until: &mut i32,
    reported: &mut i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_COMMAND);
    let mut commands = server::Commands {
        last_run,
        quiet_until: *quiet_until,
    };
    let arrival = commands.arrive(
        number,
        now,
        server::Guard {
            listen: guard & 1 != 0,
            active: guard & 2 != 0,
            enabled: guard & 4 != 0,
        },
    );
    *quiet_until = commands.quiet_until;
    match arrival {
        server::Arrival::Seen => 0,
        server::Arrival::Lost { reported: count } => {
            *reported = count;
            1
        }
        server::Arrival::Run { heeded: true } => 2,
        server::Arrival::Run { heeded: false } => 3,
    }
}

/// Whether a packet's move count is worth reading (SV_UserMove).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_move_count(count: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_MOVE_COUNT);
    i32::from(server::count_is_believable(count))
}

/// What a packet's moves may do (SV_UserMove). `flags` bits: 1 sv_pure,
/// 2 pureAuthentic, 4 gotCP, 8 client active, 16 client primed. Returns
/// 0 resend the gamestate, 1 ignore, 2 drop, 3 idle, 4 run; add 8 when the
/// first move brings the client into the game.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_move_gate(flags: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_MOVE_GATE);
    let gate = server::Mover {
        pure_server: flags & 1 != 0,
        authentic: flags & 2 != 0,
        sent_checksums: flags & 4 != 0,
        active: flags & 8 != 0,
        primed: flags & 16 != 0,
    }
    .gate();
    match gate {
        server::Gate::Resend => 0,
        server::Gate::Ignore => 1,
        server::Gate::Drop { enter } => 2 + 8 * i32::from(enter),
        server::Gate::Idle => 3,
        server::Gate::Run { enter } => 4 + 8 * i32::from(enter),
    }
}

/// Which of `count` moves run (SV_UserMove): bit `i` for move `i`.
///
/// # Safety
/// `times` points at `count` readable ints.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn idt3_rs_sv_move_due(
    times: *const i32,
    count: i32,
    last_run: i32,
    entering: i32,
) -> u32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_MOVE_DUE);
    let count = usize::try_from(count).unwrap_or(0).min(server::MOST_MOVES);
    let times = unsafe { core::slice::from_raw_parts(times, count) };
    server::due(times, last_run, entering != 0)
}

/// How long a game tick lasts (SV_Frame): milliseconds, or 0 when the time
/// scale would make it shorter than one; then the caller lowers the time
/// scale to `sv_fps / 1000` and a tick lasts 1 ms.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_tick(fps: i32, timescale: f32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_TICK);
    match (server::Pace { fps, timescale }).tick() {
        server::Tick::Lasts(ms) => ms,
        server::Tick::Floored(_) => 0,
    }
}

/// How many ticks of `tick_ms` the banked time runs (SV_Frame); what is
/// left stays in `banked`.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_spend(banked: &mut i32, tick_ms: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_SPEND);
    let run = server::spend(*banked, tick_ms);
    *banked = run.banked;
    run.ticks
}

/// What holds the frame's ticks back (SV_Frame): 0 nothing, 1 restart the
/// map (clock wraps), 2 restart the map (snapshot entity counter wraps),
/// 3 run the pending map_restart.
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_hold(
    server_time: i32,
    map_time: i32,
    restart_at: i32,
    ring_next: i32,
    ring_size: i32,
) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_HOLD);
    let clocks = server::Clocks {
        server: server_time,
        map: map_time,
        restart_at,
        ring_next,
        ring_size,
    };
    match clocks.hold() {
        server::Hold::Go => 0,
        server::Hold::ClockWraps => 1,
        server::Hold::RingWraps => 2,
        server::Hold::Restart => 3,
    }
}

/// Milliseconds until the next tick is due (SV_FrameMsec).
#[unsafe(no_mangle)]
pub extern "C" fn idt3_rs_sv_tick_wait(fps: f32, banked: i32) -> i32 {
    let _rewrite_guard = crate::stats::guard(crate::stats::seam::IDT3_RS_SV_TICK_WAIT);
    server::tick_wait(fps, banked)
}
