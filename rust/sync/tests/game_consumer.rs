//! Plays the game consumer: a client `session_frame`-shaped step that
//! advances a `SnapshotTimeline` over a fake host ring implementing the
//! real `contracts::Snapshots` trait, decodes its own entity and player
//! structs from the borrowed words, interpolates remote entities, and
//! predicts the local player with a `PredictionBuffer` and a fake,
//! non-colliding step closure (the contracts have no client trace; see
//! the crate docs). Server-side, a mover writes a `Trajectory` and the
//! player pushes into a `PredictableEventRing`, and the client rebuilds
//! the authoritative ring from words.
//!
//! The word layout below is this test game's own decision, exactly as
//! a real game's codec is: sync never sees it.

use contracts::{
    EntityNum, EntityWords, PlayerWords, SnapshotCursor, SnapshotView, Snapshots, UserCmd, Vec3,
    Word,
};
use sync::timeline::EntityStateWords;
use sync::{
    EntityKey, ErrorDecay, PredictFrame, PredictableEventRing, PredictionBuffer, PredictionReport,
    SnapEvent, SnapshotKey, SnapshotTimeline, SnapshotWindow, TimelineError, Trajectory,
    TrajectoryKind,
};

// ---- The test game's wire layout (game policy, not sync's) ----

/// Entity words: 0 number, 1 teleport epoch, 2..5 trajectory base,
/// 5..8 trajectory delta, 8 trajectory time.
const E_NUMBER: usize = 0;
const E_EPOCH: usize = 1;
const E_BASE: usize = 2;
const E_DELTA: usize = 5;
const E_TIME: usize = 8;
/// Player words: 0 command time, 1..4 origin, 4..7 velocity, 7 epoch,
/// 8 event sequence, 9..11 the two newest events.
const P_CMD_TIME: usize = 0;
const P_ORIGIN: usize = 1;
const P_VELOCITY: usize = 4;
const P_EPOCH: usize = 7;
const P_EVENT_SEQ: usize = 8;
const P_EVENTS: usize = 9;
/// Snapshot flag bit this game treats as a session restart.
const SNAP_RESTART: i32 = 4;

/// The game's predicted player.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Player {
    cmd_time_ms: i32,
    origin: Vec3,
    velocity: Vec3,
}

/// A remote entity as the game decodes it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Remote {
    num: EntityNum,
    epoch: u32,
    tr: Trajectory,
}

// ---- Fake host ring ----

struct OwnedSnap {
    number: i32,
    server_time_ms: i32,
    snap_flags: i32,
    player: PlayerWords,
    entities: Vec<EntityStateWords>,
    areamask: Vec<u8>,
}

/// A host snapshot ring and usercmd history, as `contracts::Snapshots`.
/// `visible` is how many snapshots have "arrived"; `dropped` numbers
/// answer `None` from `get`; usercmds older than `cmd_history` before
/// the newest answer `None`.
#[derive(Default)]
struct FakeHost {
    snaps: Vec<OwnedSnap>,
    visible: usize,
    dropped: Vec<i32>,
    cmds: Vec<UserCmd>,
    cmd_history: i32,
    gets: usize,
}

impl FakeHost {
    fn push_snapshot(&mut self, server_time_ms: i32, player: &Player, remotes: &[Remote]) {
        let number = self.snaps.len() as i32 + 1;
        self.snaps.push(OwnedSnap {
            number,
            server_time_ms,
            snap_flags: 0,
            player: encode_player(player, 0),
            entities: remotes.iter().map(encode_remote).collect(),
            areamask: vec![0; 32],
        });
    }

    fn arrive(&mut self, count: usize) {
        self.visible = (self.visible + count).min(self.snaps.len());
    }

    fn push_cmd(&mut self, server_time: i32, forward: i8) {
        self.cmds.push(UserCmd {
            server_time,
            angles: [0; 3],
            buttons: 0,
            weapon: 0,
            forward,
            right: 0,
            up: 0,
        });
    }

    fn view(snap: &OwnedSnap) -> SnapshotView<'_> {
        SnapshotView {
            number: snap.number,
            server_time_ms: snap.server_time_ms,
            snap_flags: snap.snap_flags,
            ping: 0,
            player: snap.player.words(),
            entities: &snap.entities,
            areamask: &snap.areamask,
            server_command_sequence: 0,
        }
    }
}

impl Snapshots for FakeHost {
    fn current(&self) -> Option<SnapshotView<'_>> {
        self.snaps[..self.visible].last().map(Self::view)
    }
    fn get(&mut self, number: i32) -> Option<SnapshotView<'_>> {
        self.gets += 1;
        if self.dropped.contains(&number) || number < 1 || number as usize > self.visible {
            return None;
        }
        Some(Self::view(&self.snaps[number as usize - 1]))
    }
    fn cursor(&self) -> SnapshotCursor {
        self.current()
            .map(|v| SnapshotCursor {
                number: v.number,
                server_time_ms: v.server_time_ms,
            })
            .unwrap_or_default()
    }
    fn server_command(&mut self, _number: i32) -> Option<Vec<u8>> {
        None
    }
    fn configstring(&self, _index: u32) -> &[u8] {
        &[]
    }
    fn current_cmd_number(&self) -> i32 {
        self.cmds.len() as i32
    }
    fn usercmd(&mut self, number: i32) -> Option<UserCmd> {
        let newest = self.cmds.len() as i32;
        if number < 1
            || number > newest
            || (self.cmd_history > 0 && newest - number >= self.cmd_history)
        {
            return None;
        }
        Some(self.cmds[number as usize - 1])
    }
}

// ---- The game's codec ----

fn encode_vec(words: &mut [Word], at: usize, v: Vec3) {
    for i in 0..3 {
        words[at + i] = Word::from_f32(v[i]);
    }
}

fn decode_vec(words: &[Word], at: usize) -> Vec3 {
    [
        words[at].as_f32(),
        words[at + 1].as_f32(),
        words[at + 2].as_f32(),
    ]
}

fn encode_remote(r: &Remote) -> EntityStateWords {
    let mut w = *EntityWords::zeroed().words();
    w[E_NUMBER] = Word::from_u32(r.num.get());
    w[E_EPOCH] = Word::from_u32(r.epoch);
    encode_vec(&mut w, E_BASE, r.tr.base);
    encode_vec(&mut w, E_DELTA, r.tr.delta);
    w[E_TIME] = Word::from_i32(r.tr.time_ms);
    w
}

fn decode_remote(w: &EntityStateWords) -> Remote {
    Remote {
        num: EntityNum::new(w[E_NUMBER].as_i32(), 1024).expect("test numbers are in range"),
        epoch: w[E_EPOCH].as_u32(),
        tr: Trajectory {
            kind: TrajectoryKind::Linear,
            time_ms: w[E_TIME].as_i32(),
            duration_ms: 0,
            base: decode_vec(w, E_BASE),
            delta: decode_vec(w, E_DELTA),
        },
    }
}

fn encode_player(p: &Player, epoch: u32) -> PlayerWords {
    let mut w = PlayerWords::zeroed();
    w.set_word(P_CMD_TIME, Word::from_i32(p.cmd_time_ms));
    for i in 0..3 {
        w.set_word(P_ORIGIN + i, Word::from_f32(p.origin[i]));
        w.set_word(P_VELOCITY + i, Word::from_f32(p.velocity[i]));
    }
    w.set_word(P_EPOCH, Word::from_u32(epoch));
    w
}

fn decode_player(view: &SnapshotView<'_>) -> Player {
    Player {
        cmd_time_ms: view.player[P_CMD_TIME].as_i32(),
        origin: decode_vec(view.player, P_ORIGIN),
        velocity: decode_vec(view.player, P_VELOCITY),
    }
}

/// Server side: codes the event ring's sequence and its two newest
/// events into the player words (absent events as 0).
fn encode_events(w: &mut PlayerWords, ring: &PredictableEventRing<u32, 2>) {
    let seq = ring.sequence();
    w.set_word(P_EVENT_SEQ, Word::from_u32(seq));
    for i in 0..2u32 {
        let event = ring.get(seq.wrapping_sub(2 - i)).unwrap_or(0);
        w.set_word(P_EVENTS + i as usize, Word::from_u32(event));
    }
}

/// Client side: the authoritative ring rebuilt from decoded words.
fn decode_events(view: &SnapshotView<'_>) -> PredictableEventRing<u32, 2> {
    let seq = view.player[P_EVENT_SEQ].as_u32();
    let latest = [
        view.player[P_EVENTS].as_u32(),
        view.player[P_EVENTS + 1].as_u32(),
    ];
    let held = seq.min(2) as usize;
    PredictableEventRing::from_latest(seq, &latest[2 - held..])
}

/// The game's entity identity closure.
fn entity_key(w: &EntityStateWords) -> Result<Option<EntityKey>, GameErr> {
    let r = decode_remote(w);
    Ok(Some(EntityKey {
        num: r.num,
        epoch: r.epoch,
    }))
}

/// The game's snapshot identity closure.
fn snapshot_key(view: &SnapshotView<'_>) -> Result<SnapshotKey, GameErr> {
    Ok(SnapshotKey {
        epoch: (view.snap_flags & SNAP_RESTART != 0) as u32,
        player_epoch: view.player[P_EPOCH].as_u32(),
    })
}

/// The game's error type (a stand-in for `GameFault`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GameErr(&'static str);

/// The fake, non-colliding step: forward moves +x at 1 unit/ms per
/// 127 forwardmove. `steps` counts calls; `fail_at` fails the Nth.
struct Stepper {
    steps: usize,
    fail_at: Option<usize>,
}

impl Stepper {
    fn step(&mut self, p: &mut Player, cmd: &UserCmd) -> Result<(), GameErr> {
        if self.fail_at == Some(self.steps) {
            return Err(GameErr("step failed"));
        }
        self.steps += 1;
        let dt = (cmd.server_time - p.cmd_time_ms) as f32;
        let speed = cmd.forward as f32 / 127.0;
        p.velocity = [speed * 1000.0, 0.0, 0.0];
        p.origin[0] += speed * dt;
        p.cmd_time_ms = cmd.server_time;
        Ok(())
    }
}

/// The game's predicates: unacceptable beyond 1 unit, visible beyond
/// 0.1 unit (squared lengths, no sqrt needed).
fn unacceptable(saved: &Player, auth: &Player) -> bool {
    dist2(saved.origin, auth.origin) > 1.0
}

fn visible(old: &Player, new: &Player) -> Option<Vec3> {
    // The displacement beyond the motion the old prediction already
    // expected over the interval between the two prediction times.
    let dt = (new.cmd_time_ms - old.cmd_time_ms) as f32 * 0.001;
    let expected = [
        old.origin[0] + old.velocity[0] * dt,
        old.origin[1] + old.velocity[1] * dt,
        old.origin[2] + old.velocity[2] * dt,
    ];
    let d = [
        expected[0] - new.origin[0],
        expected[1] - new.origin[1],
        expected[2] - new.origin[2],
    ];
    (dist2(expected, new.origin) > 0.01).then_some(d)
}

fn dist2(a: Vec3, b: Vec3) -> f32 {
    (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum()
}

/// One client frame as a native `ClientGame::session_frame` would run
/// it: advance the timeline, record events, interpolate remotes,
/// predict the player.
struct Session {
    timeline: SnapshotTimeline,
    prediction: PredictionBuffer<Player>,
    events: Vec<SnapEvent>,
}

struct FrameOut {
    window: Option<SnapshotWindow>,
    report: Option<PredictionReport>,
}

impl Session {
    fn new() -> Self {
        Session {
            timeline: SnapshotTimeline::new(),
            prediction: PredictionBuffer::new(),
            events: Vec::new(),
        }
    }

    fn frame(
        &mut self,
        host: &mut FakeHost,
        stepper: &mut Stepper,
        render_time_ms: i32,
        prev_frame_ms: i32,
    ) -> Result<FrameOut, TimelineError<GameErr>> {
        let events = &mut self.events;
        let window =
            self.timeline
                .advance(host, render_time_ms, entity_key, snapshot_key, |e| {
                    events.push(e);
                    Ok(())
                })?;
        let Some(auth) = host.current().map(|v| decode_player(&v)) else {
            return Ok(FrameOut {
                window,
                report: None,
            });
        };
        let frame = PredictFrame {
            auth_cmd_time_ms: auth.cmd_time_ms,
            error_time_ms: prev_frame_ms,
            decay: ErrorDecay::Linear { decay_ms: 100 },
        };
        let report = self
            .prediction
            .predict(
                &auth,
                frame,
                host,
                |p, cmd| stepper.step(p, cmd),
                unacceptable,
                visible,
            )
            .map_err(TimelineError::Caller)?;
        Ok(FrameOut {
            window,
            report: Some(report),
        })
    }
}

fn remote(num: u32, epoch: u32, base: Vec3, delta: Vec3, time_ms: i32) -> Remote {
    Remote {
        num: EntityNum::new(num as i32, 1024).unwrap(),
        epoch,
        tr: Trajectory {
            kind: TrajectoryKind::Linear,
            time_ms,
            duration_ms: 0,
            base,
            delta,
        },
    }
}

// ---- Timeline over snapshots ----

fn player(cmd_time_ms: i32, x: f32) -> Player {
    Player {
        cmd_time_ms,
        origin: [x, 0.0, 0.0],
        velocity: [1000.0, 0.0, 0.0],
    }
}

fn num(n: u32) -> EntityNum {
    EntityNum::new(n as i32, 1024).unwrap()
}

fn advance<const CAP: usize>(
    timeline: &mut SnapshotTimeline<CAP>,
    host: &mut FakeHost,
    render_time_ms: i32,
) -> Result<(Option<SnapshotWindow>, Vec<SnapEvent>), TimelineError<GameErr>> {
    let mut events = Vec::new();
    let window = timeline.advance(host, render_time_ms, entity_key, snapshot_key, |e| {
        events.push(e);
        Ok(())
    })?;
    Ok((window, events))
}

#[test]
fn no_snapshot_yet_gives_no_window_and_no_events() {
    let mut host = FakeHost::default();
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1000).unwrap();
    assert_eq!(window, None);
    assert!(events.is_empty());
    assert_eq!(timeline.processed_snap_num(), 0);
    assert_eq!(timeline.prev(), None);
}

#[test]
fn first_snapshot_resets_and_enters_every_entity() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(3, 0, [0.0; 3], [10.0, 0.0, 0.0], 1000),
            remote(7, 0, [0.0, 50.0, 0.0], [0.0; 3], 1000),
        ],
    );
    host.arrive(1);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1000).unwrap();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7))
        ]
    );
    let window = window.unwrap();
    assert_eq!(window.prev.number, 1);
    assert_eq!(window.next, None);
    assert_eq!(window.fraction, 0.0);
    assert!(timeline.is_present(num(3)));
    assert!(timeline.is_present(num(7)));
    assert!(!timeline.is_present(num(9)));
    assert_eq!(timeline.processed_snap_num(), 1);
}

#[test]
fn interpolates_between_prev_and_next_with_clamped_fraction() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[remote(3, 0, [0.0; 3], [100.0, 0.0, 0.0], 1000)],
    );
    host.push_snapshot(
        1050,
        &player(1048, 48.0),
        &[remote(3, 0, [5.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1050)],
    );
    host.arrive(2);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1025).unwrap();
    assert_eq!(
        events,
        vec![SnapEvent::Reset { number: 1 }, SnapEvent::EnterPvs(num(3))]
    );
    let window = window.unwrap();
    assert_eq!(window.prev.number, 1);
    assert_eq!(window.next.unwrap().number, 2);
    assert_eq!(window.fraction, 0.5);
    let prev_tr = decode_remote(&host.get(1).unwrap().entities[0]).tr;
    let next_tr = decode_remote(&host.get(2).unwrap().entities[0]).tr;
    assert_eq!(window.interpolate(&prev_tr, &next_tr), [2.5, 0.0, 0.0]);
    assert!(timeline.interpolates(num(3)));
    let (window, events) = advance(&mut timeline, &mut host, 990).unwrap();
    assert!(events.is_empty());
    assert_eq!(window.unwrap().fraction, 0.0);
}

#[test]
fn transition_reports_leave_enter_and_carry_over() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(3, 0, [0.0; 3], [0.0; 3], 1000),
            remote(7, 0, [0.0; 3], [0.0; 3], 1000),
        ],
    );
    host.push_snapshot(
        1050,
        &player(1048, 48.0),
        &[
            remote(7, 0, [0.0; 3], [0.0; 3], 1050),
            remote(9, 0, [0.0; 3], [0.0; 3], 1050),
        ],
    );
    host.arrive(2);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1050).unwrap();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7)),
            SnapEvent::LeavePvs(num(3)),
            SnapEvent::Transition(num(7)),
            SnapEvent::EnterPvs(num(9)),
        ]
    );
    assert_eq!(window.unwrap().prev.number, 2);
    assert!(!timeline.is_present(num(3)));
    assert!(timeline.is_present(num(7)));
    assert!(timeline.is_present(num(9)));
}

#[test]
fn teleport_epoch_change_stops_interpolation() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(3, 0, [0.0; 3], [0.0; 3], 1000),
            remote(7, 0, [0.0; 3], [0.0; 3], 1000),
        ],
    );
    host.push_snapshot(
        1050,
        &player(1048, 48.0),
        &[
            remote(3, 0, [0.0; 3], [0.0; 3], 1050),
            remote(7, 1, [500.0, 0.0, 0.0], [0.0; 3], 1050),
        ],
    );
    host.snaps[1].player = encode_player(&player(1048, 48.0), 1);
    host.arrive(2);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (_, events) = advance(&mut timeline, &mut host, 1025).unwrap();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7)),
            SnapEvent::Teleport(num(7)),
            SnapEvent::PlayerTeleport,
        ]
    );
    assert!(!timeline.interpolates(num(7)));
    assert!(timeline.interpolates(num(3)));
    assert!(!timeline.player_interpolates());
}

#[test]
fn session_epoch_change_resets_everything() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(3, 0, [0.0; 3], [0.0; 3], 1000),
            remote(7, 0, [0.0; 3], [0.0; 3], 1000),
        ],
    );
    host.push_snapshot(
        1050,
        &player(1048, 48.0),
        &[remote(9, 0, [0.0; 3], [0.0; 3], 1050)],
    );
    host.snaps[1].snap_flags = SNAP_RESTART;
    host.arrive(2);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1050).unwrap();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7)),
            SnapEvent::Reset { number: 2 },
            SnapEvent::EnterPvs(num(9)),
        ]
    );
    assert_eq!(window.unwrap().prev.number, 2);
    assert!(!timeline.is_present(num(3)));
    assert!(timeline.is_present(num(9)));
}

#[test]
fn dropped_snapshots_are_skipped_and_slow_frames_consume_several() {
    let mut host = FakeHost::default();
    let sets: [&[u32]; 5] = [&[3], &[3, 7], &[3, 7, 9], &[7, 9], &[7, 9, 11]];
    for (i, set) in sets.iter().enumerate() {
        let time = 1000 + 50 * i as i32;
        let remotes: Vec<_> = set
            .iter()
            .map(|&n| remote(n, 0, [0.0; 3], [0.0; 3], time))
            .collect();
        host.push_snapshot(time, &player(time, 0.0), &remotes);
    }
    host.dropped = vec![3];
    host.arrive(5);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let (window, events) = advance(&mut timeline, &mut host, 1200).unwrap();
    assert_eq!(window.unwrap().prev.number, 5);
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::Transition(num(3)),
            SnapEvent::EnterPvs(num(7)),
            SnapEvent::LeavePvs(num(3)),
            SnapEvent::Transition(num(7)),
            SnapEvent::EnterPvs(num(9)),
            SnapEvent::Transition(num(7)),
            SnapEvent::Transition(num(9)),
            SnapEvent::EnterPvs(num(11)),
        ]
    );
    assert_eq!(timeline.processed_snap_num(), 5);
    let gets = host.gets;
    let (_, events) = advance(&mut timeline, &mut host, 1200).unwrap();
    assert!(events.is_empty());
    assert_eq!(host.gets, gets, "dropped snapshot must not be read again");
}

#[test]
fn backwards_time_and_numbers_are_errors_and_change_nothing() {
    // Time going backwards on the next snapshot.
    let mut host = FakeHost::default();
    host.push_snapshot(
        1050,
        &player(1048, 48.0),
        &[remote(3, 0, [0.0; 3], [0.0; 3], 1050)],
    );
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[remote(3, 0, [0.0; 3], [0.0; 3], 1000)],
    );
    host.arrive(1);
    let mut timeline = SnapshotTimeline::<1024>::new();
    advance(&mut timeline, &mut host, 1050).unwrap();
    host.arrive(1);
    let err = advance(&mut timeline, &mut host, 1050).unwrap_err();
    assert_eq!(
        err,
        TimelineError::TimeWentBackwards {
            prev_ms: 1050,
            next_ms: 1000
        }
    );
    assert_eq!(timeline.prev().unwrap().number, 1);
    assert_eq!(timeline.next(), None);
    assert_eq!(timeline.processed_snap_num(), 1);
    assert!(timeline.is_present(num(3)));
    // Snapshot numbers going backwards.
    host.visible = 0;
    let err = advance(&mut timeline, &mut host, 1050).unwrap_err();
    assert_eq!(
        err,
        TimelineError::SnapshotsWentBackwards {
            processed: 1,
            latest: 0
        }
    );
    assert_eq!(timeline.prev().unwrap().number, 1);

    // Entity number past capacity.
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[remote(9, 0, [0.0; 3], [0.0; 3], 1000)],
    );
    host.arrive(1);
    let mut small = SnapshotTimeline::<8>::new();
    let err = advance(&mut small, &mut host, 1000).unwrap_err();
    assert_eq!(err, TimelineError::EntityOutOfRange(num(9)));
    assert_eq!(small.prev(), None);
    assert_eq!(small.processed_snap_num(), 0);

    // Two entities keyed with one number.
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(7, 0, [0.0; 3], [0.0; 3], 1000),
            remote(7, 0, [1.0, 0.0, 0.0], [0.0; 3], 1000),
        ],
    );
    host.arrive(1);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let err = advance(&mut timeline, &mut host, 1000).unwrap_err();
    assert_eq!(err, TimelineError::DuplicateEntity(num(7)));
    assert_eq!(timeline.prev(), None);
    assert_eq!(timeline.processed_snap_num(), 0);
}

#[test]
fn closure_error_leaves_timeline_unchanged_and_redelivers() {
    let mut host = FakeHost::default();
    host.push_snapshot(
        1000,
        &player(1000, 0.0),
        &[
            remote(3, 0, [0.0; 3], [0.0; 3], 1000),
            remote(7, 0, [0.0; 3], [0.0; 3], 1000),
        ],
    );
    host.arrive(1);
    let mut timeline = SnapshotTimeline::<1024>::new();
    let mut delivered = 0;
    let err = timeline
        .advance(&mut host, 1000, entity_key, snapshot_key, |_| {
            delivered += 1;
            if delivered == 2 {
                Err(GameErr("sink failed"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
    assert_eq!(err, TimelineError::Caller(GameErr("sink failed")));
    assert_eq!(timeline.prev(), None);
    assert_eq!(timeline.processed_snap_num(), 0);
    assert!(!timeline.is_present(num(3)));
    let (_, events) = advance(&mut timeline, &mut host, 1000).unwrap();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7))
        ]
    );
    let (_, events) = advance(&mut timeline, &mut host, 1000).unwrap();
    assert!(events.is_empty());
}

// ---- Prediction replay ----

fn predict(
    buffer: &mut PredictionBuffer<Player>,
    host: &mut FakeHost,
    stepper: &mut Stepper,
    auth: &Player,
    error_time_ms: i32,
) -> Result<PredictionReport, GameErr> {
    buffer.predict(
        auth,
        PredictFrame {
            auth_cmd_time_ms: auth.cmd_time_ms,
            error_time_ms,
            decay: ErrorDecay::Linear { decay_ms: 100 },
        },
        host,
        |p, cmd| stepper.step(p, cmd),
        unacceptable,
        visible,
    )
}

/// Frame 1 shared by the reconciliation cases: commands 1..4 at
/// 1008..1032 predicted from an authoritative state at 1000, so the
/// saved states hold origins 8, 16, 24, 32 and the prediction is 32.
fn predicted_four_cmds() -> (FakeHost, Stepper, PredictionBuffer<Player>) {
    let mut host = FakeHost::default();
    for time in [1008, 1016, 1024, 1032] {
        host.push_cmd(time, 127);
    }
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1000, 0.0),
        1000,
    )
    .unwrap();
    assert_eq!(report.replayed, 4);
    assert_eq!(buffer.predicted().unwrap().origin, [32.0, 0.0, 0.0]);
    (host, stepper, buffer)
}

#[test]
fn replays_only_unacknowledged_cmds() {
    let mut host = FakeHost::default();
    for time in [1008, 1016, 1024, 1032] {
        host.push_cmd(time, 127);
    }
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 16.0),
        1016,
    )
    .unwrap();
    assert_eq!(report.start, sync::ReplayStart::Authoritative);
    assert_eq!(report.replayed, 2);
    assert_eq!(stepper.steps, 2);
    assert!(!report.unacceptable);
    assert!(!report.history_exhausted);
    assert_eq!(report.new_error, None);
    let predicted = buffer.predicted().unwrap();
    assert_eq!(predicted.cmd_time_ms, 1032);
    assert_eq!(predicted.origin, [32.0, 0.0, 0.0]);
}

#[test]
fn reconciles_from_saved_state_within_tolerance() {
    let (mut host, mut stepper, mut buffer) = predicted_four_cmds();
    host.push_cmd(1040, 127);
    // Server acknowledges command 2, half a unit off the saved state:
    // within tolerance, so the chain is trusted and only the command
    // built since the last frame runs.
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 16.5),
        1032,
    )
    .unwrap();
    assert_eq!(report.start, sync::ReplayStart::Cached { cmd_number: 4 });
    assert_eq!(report.replayed, 1);
    assert_eq!(stepper.steps, 5);
    assert!(!report.unacceptable);
    assert_eq!(report.new_error, None);
    assert_eq!(buffer.predicted().unwrap().origin, [40.0, 0.0, 0.0]);
    assert_eq!(buffer.predicted().unwrap().cmd_time_ms, 1040);
}

#[test]
fn unacceptable_error_snaps_to_authoritative() {
    let (mut host, mut stepper, mut buffer) = predicted_four_cmds();
    host.push_cmd(1040, 127);
    // Five units off the saved state at command 2: snap and replay
    // every unacknowledged command from the authoritative state.
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 21.0),
        1032,
    )
    .unwrap();
    assert!(report.unacceptable);
    assert_eq!(report.start, sync::ReplayStart::Authoritative);
    assert_eq!(report.replayed, 3);
    assert_eq!(report.new_error, Some([-5.0, 0.0, 0.0]));
    assert_eq!(buffer.predicted().unwrap().origin, [45.0, 0.0, 0.0]);
    assert_eq!(buffer.error(), ([-5.0, 0.0, 0.0], 1032));
    // A later frame reconciles against the post-snap chain (saved
    // command 3 at origin 29), not the stale pre-snap one (origin 24,
    // which would have judged this authoritative state unacceptable).
    host.push_cmd(1048, 127);
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1024, 29.0),
        1040,
    )
    .unwrap();
    assert!(!report.unacceptable);
    assert_eq!(report.start, sync::ReplayStart::Cached { cmd_number: 5 });
    assert_eq!(report.replayed, 1);
    assert_eq!(buffer.predicted().unwrap().origin, [53.0, 0.0, 0.0]);
}

#[test]
fn smooth_decay_converges_after_a_correction() {
    let (mut host, mut stepper, mut buffer) = predicted_four_cmds();
    host.push_cmd(1040, 127);
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 21.0),
        2000,
    )
    .unwrap();
    assert_eq!(report.new_error, Some([-5.0, 0.0, 0.0]));
    let decay = ErrorDecay::Linear { decay_ms: 100 };
    assert_eq!(buffer.decayed_error(2000, decay), [-5.0, 0.0, 0.0]);
    assert_eq!(buffer.decayed_error(2050, decay), [-2.5, 0.0, 0.0]);
    assert_eq!(buffer.decayed_error(2100, decay), [0.0; 3]);
    // A second correction before the first has decayed is added to
    // the decayed residual: -2.5 + 3 = 0.5, restamped at 2050.
    host.push_cmd(1048, 127);
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1024, 26.0),
        2050,
    )
    .unwrap();
    assert!(report.unacceptable);
    assert_eq!(report.new_error, Some([3.0, 0.0, 0.0]));
    assert_eq!(buffer.error(), ([0.5, 0.0, 0.0], 2050));
    assert_eq!(buffer.decayed_error(2050, decay), [0.5, 0.0, 0.0]);
    assert_eq!(buffer.decayed_error(2100, decay), [0.25, 0.0, 0.0]);
    assert_eq!(buffer.decayed_error(2150, decay), [0.0; 3]);
}

#[test]
fn exhausted_history_predicts_authoritative_unreplayed() {
    let mut host = FakeHost {
        cmd_history: 4,
        ..Default::default()
    };
    for i in 0..8 {
        host.push_cmd(1000 + 8 * i, 127);
    }
    // The host holds only commands at 1032..1056; the authoritative
    // state at 1008 needs commands that are gone.
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    let auth = player(1008, 8.0);
    let report = predict(&mut buffer, &mut host, &mut stepper, &auth, 1008).unwrap();
    assert!(report.history_exhausted);
    assert_eq!(report.replayed, 0);
    assert_eq!(stepper.steps, 0);
    assert_eq!(report.start, sync::ReplayStart::Authoritative);
    assert_eq!(buffer.predicted(), Some(&auth));
}

#[test]
fn authoritative_time_between_held_cmds_still_replays() {
    // More commands than the buffer's 64-command window, so the
    // oldest held command in the window is not number 1. The
    // authoritative time falls between commands 90 and 91; that is
    // not history exhaustion, and every held command after it
    // replays. (Regression: this used to report exhausted and snap.)
    let mut host = FakeHost::default();
    for i in 1..=100 {
        host.push_cmd(1000 + 8 * i, 127);
    }
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1724, 724.0),
        1724,
    )
    .unwrap();
    assert!(!report.history_exhausted);
    assert_eq!(report.replayed, 10);
    assert_eq!(buffer.predicted().unwrap().cmd_time_ms, 1800);
    assert_eq!(buffer.predicted().unwrap().origin, [800.0, 0.0, 0.0]);

    // An authoritative time older than the oldest held command in
    // the window is genuinely exhausted: commands between it and
    // the window are missing, so nothing replays.
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    let auth = player(1000, 0.0);
    let report = predict(&mut buffer, &mut host, &mut stepper, &auth, 1000).unwrap();
    assert!(report.history_exhausted);
    assert_eq!(report.replayed, 0);
    assert_eq!(buffer.predicted(), Some(&auth));
}

#[test]
fn step_error_leaves_buffer_unchanged() {
    let mut host = FakeHost::default();
    for time in [1008, 1016, 1024] {
        host.push_cmd(time, 127);
    }
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut buffer = PredictionBuffer::new();
    predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1000, 0.0),
        1000,
    )
    .unwrap();
    assert_eq!(buffer.predicted().unwrap().origin, [24.0, 0.0, 0.0]);
    for time in [1032, 1040, 1048] {
        host.push_cmd(time, 127);
    }
    stepper.fail_at = Some(stepper.steps + 1);
    let err = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 16.0),
        1024,
    )
    .unwrap_err();
    assert_eq!(err, GameErr("step failed"));
    assert_eq!(buffer.predicted().unwrap().origin, [24.0, 0.0, 0.0]);
    assert_eq!(buffer.predicted().unwrap().cmd_time_ms, 1024);
    assert_eq!(buffer.error(), ([0.0; 3], 0));
    // The cache is intact: the retry resumes from saved command 3.
    stepper.fail_at = None;
    let report = predict(
        &mut buffer,
        &mut host,
        &mut stepper,
        &player(1016, 16.0),
        1024,
    )
    .unwrap();
    assert_eq!(report.start, sync::ReplayStart::Cached { cmd_number: 3 });
    assert_eq!(report.replayed, 3);
    assert_eq!(buffer.predicted().unwrap().origin, [48.0, 0.0, 0.0]);
}

#[test]
fn two_independent_buffers_predict_player_and_vehicle() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Vehicle {
        cmd_time_ms: i32,
        angle: f32,
    }
    let mut host = FakeHost::default();
    for time in [1008, 1016] {
        host.push_cmd(time, 127);
    }
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut player_buffer: PredictionBuffer<Player> = PredictionBuffer::new();
    let mut vehicle_buffer: PredictionBuffer<Vehicle> = PredictionBuffer::new();
    let frame = |auth_cmd_time_ms| PredictFrame {
        auth_cmd_time_ms,
        error_time_ms: auth_cmd_time_ms,
        decay: ErrorDecay::None,
    };
    let vehicle_step = |v: &mut Vehicle, cmd: &UserCmd| -> Result<(), GameErr> {
        v.angle += (cmd.server_time - v.cmd_time_ms) as f32 * 0.25;
        v.cmd_time_ms = cmd.server_time;
        Ok(())
    };
    let report = predict(
        &mut player_buffer,
        &mut host,
        &mut stepper,
        &player(1000, 0.0),
        1000,
    )
    .unwrap();
    assert_eq!(report.replayed, 2);
    let report = vehicle_buffer
        .predict(
            &Vehicle {
                cmd_time_ms: 1000,
                angle: 0.0,
            },
            frame(1000),
            &mut host,
            vehicle_step,
            |saved: &Vehicle, auth: &Vehicle| (saved.angle - auth.angle).abs() > 1.0,
            |_: &Vehicle, _: &Vehicle| None,
        )
        .unwrap();
    assert_eq!(report.replayed, 2);
    assert_eq!(vehicle_buffer.predicted().unwrap().angle, 4.0);
    host.push_cmd(1024, 127);
    let report = predict(
        &mut player_buffer,
        &mut host,
        &mut stepper,
        &player(1008, 8.0),
        1016,
    )
    .unwrap();
    assert_eq!(report.start, sync::ReplayStart::Cached { cmd_number: 2 });
    assert_eq!(report.replayed, 1);
    let report = vehicle_buffer
        .predict(
            &Vehicle {
                cmd_time_ms: 1008,
                angle: 2.0,
            },
            frame(1008),
            &mut host,
            vehicle_step,
            |saved: &Vehicle, auth: &Vehicle| (saved.angle - auth.angle).abs() > 1.0,
            |_: &Vehicle, _: &Vehicle| None,
        )
        .unwrap();
    assert_eq!(report.start, sync::ReplayStart::Cached { cmd_number: 2 });
    assert_eq!(report.replayed, 1);
    assert_eq!(vehicle_buffer.predicted().unwrap().angle, 6.0);
    player_buffer.reset();
    assert_eq!(player_buffer.predicted(), None);
    assert_eq!(vehicle_buffer.predicted().unwrap().angle, 6.0);
}

// ---- Events across server and client ----

#[test]
fn predicted_and_authoritative_events_fire_once() {
    // Server: jump (11), land (12) coded into the player words.
    let mut server = PredictableEventRing::<u32, 2>::new();
    server.push(11);
    server.push(12);
    let mut words = encode_player(&player(1000, 0.0), 0);
    encode_events(&mut words, &server);
    let view = SnapshotView {
        number: 1,
        server_time_ms: 1000,
        snap_flags: 0,
        ping: 0,
        player: words.words(),
        entities: &[],
        areamask: &[],
        server_command_sequence: 0,
    };
    // Client predicted the same two events in its step.
    let mut predicted = PredictableEventRing::<u32, 2>::new();
    predicted.push(11);
    predicted.push(12);
    let mut cursor = 0;
    assert_eq!(
        predicted.drain_since(&mut cursor).collect::<Vec<_>>(),
        vec![(0, 11), (1, 12)]
    );
    assert_eq!(predicted.drain_since(&mut cursor).count(), 0);
    let authoritative = decode_events(&view);
    assert_eq!(sync::mispredicted(&predicted, &authoritative).count(), 0);
    // The server actually landed differently: exactly one correction.
    let mut server = PredictableEventRing::<u32, 2>::new();
    server.push(11);
    server.push(99);
    let mut words = encode_player(&player(1000, 0.0), 0);
    encode_events(&mut words, &server);
    let view = SnapshotView {
        player: words.words(),
        ..view
    };
    let authoritative = decode_events(&view);
    assert_eq!(
        sync::mispredicted(&predicted, &authoritative).collect::<Vec<_>>(),
        vec![(1, 99)]
    );
}

// ---- End to end and determinism ----

struct FrameRecord {
    prev_number: i32,
    next_number: Option<i32>,
    fraction_bits: u32,
    events: Vec<SnapEvent>,
    predicted_origin_bits: [u32; 3],
    predicted_cmd_time_ms: i32,
    decayed_error_bits: [u32; 3],
    remote_bits: [u32; 3],
    replayed: u32,
}

/// Twenty client frames at 16 ms, snapshots every 50 ms, render time
/// 25 ms behind client time. Entity 3 moves linearly and teleports in
/// snapshot 4; entity 7 leaves for snapshots 4-5 and re-enters in 6.
fn run_session() -> Vec<FrameRecord> {
    let mut host = FakeHost::default();
    let snap_times = [1000, 1050, 1100, 1150, 1200, 1250, 1300];
    let auth_times = [1000, 1048, 1096, 1144, 1192, 1240, 1288];
    for (i, (&time, &auth)) in snap_times.iter().zip(&auth_times).enumerate() {
        let mover = if i < 3 {
            remote(3, 0, [0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 1000)
        } else {
            remote(3, 1, [100.0, 0.0, 0.0], [10.0, 0.0, 0.0], 1150)
        };
        let mut remotes = vec![mover];
        if !(3..5).contains(&i) {
            remotes.push(remote(7, 0, [0.0, 50.0, 0.0], [0.0; 3], time));
        }
        host.push_snapshot(time, &player(auth, (auth - 1000) as f32), &remotes);
    }
    let mut session = Session::new();
    let mut stepper = Stepper {
        steps: 0,
        fail_at: None,
    };
    let mut records = Vec::new();
    for frame in 0..20 {
        let client_ms = 1000 + 16 * frame;
        let render_ms = client_ms - 25;
        host.push_cmd(client_ms, 127);
        let arrived = snap_times.iter().filter(|&&t| t <= client_ms).count();
        host.visible = arrived;
        let events_before = session.events.len();
        let out = session
            .frame(&mut host, &mut stepper, render_ms, client_ms - 16)
            .unwrap();
        let window = out.window.expect("first snapshot arrives in frame 0");
        // Interpolate entity 3 as the game would, from decoded words.
        let decode_mover = |host: &mut FakeHost, number: i32| {
            host.get(number)
                .unwrap()
                .entities
                .iter()
                .map(decode_remote)
                .find(|r| r.num == num(3))
                .unwrap()
                .tr
        };
        let prev_tr = decode_mover(&mut host, window.prev.number);
        let next_tr = window
            .next
            .map(|next| decode_mover(&mut host, next.number))
            .unwrap_or(prev_tr);
        let remote_pos = window.interpolate(&prev_tr, &next_tr);
        let predicted = *session.prediction.predicted().unwrap();
        let decayed = session
            .prediction
            .decayed_error(client_ms, ErrorDecay::Linear { decay_ms: 100 });
        records.push(FrameRecord {
            prev_number: window.prev.number,
            next_number: window.next.map(|next| next.number),
            fraction_bits: window.fraction.to_bits(),
            events: session.events[events_before..].to_vec(),
            predicted_origin_bits: predicted.origin.map(f32::to_bits),
            predicted_cmd_time_ms: predicted.cmd_time_ms,
            decayed_error_bits: decayed.map(f32::to_bits),
            remote_bits: remote_pos.map(f32::to_bits),
            replayed: out.report.unwrap().replayed,
        });
    }
    records
}

#[test]
fn session_plays_snapshots_and_prediction_end_to_end() {
    let records = run_session();
    assert_eq!(records.len(), 20);
    for (frame, record) in records.iter().enumerate() {
        let client_ms = 1000 + 16 * frame as i32;
        // Prediction tracks the newest command exactly: authoritative
        // origin plus the unacknowledged forward motion.
        assert_eq!(record.predicted_cmd_time_ms, client_ms, "frame {frame}");
        assert_eq!(
            f32::from_bits(record.predicted_origin_bits[0]),
            (client_ms - 1000) as f32,
            "frame {frame}"
        );
        assert_eq!(
            record.decayed_error_bits,
            [0.0f32.to_bits(); 3],
            "frame {frame}"
        );
        let fraction = f32::from_bits(record.fraction_bits);
        assert!((0.0..=1.0).contains(&fraction), "frame {frame}");
        if frame > 0 {
            assert_eq!(
                record.replayed, 1,
                "frame {frame}: cache should absorb the rest"
            );
        }
    }
    // Frame 4 (client 1064, render 1039) interpolates between
    // snapshots 1 and 2 at 39/50; entity 3 goes 0 -> 0.5 across them.
    let record = &records[4];
    assert_eq!(record.prev_number, 1);
    assert_eq!(record.next_number, Some(2));
    assert_eq!(f32::from_bits(record.fraction_bits), 39.0 / 50.0);
    assert!((f32::from_bits(record.remote_bits[0]) - 0.39).abs() < 1e-6);
    let events: Vec<SnapEvent> = records
        .iter()
        .flat_map(|r| r.events.iter().copied())
        .collect();
    assert_eq!(
        events,
        vec![
            SnapEvent::Reset { number: 1 },
            SnapEvent::EnterPvs(num(3)),
            SnapEvent::EnterPvs(num(7)),
            SnapEvent::Transition(num(3)),
            SnapEvent::Transition(num(7)),
            SnapEvent::Transition(num(3)),
            SnapEvent::Transition(num(7)),
            SnapEvent::Teleport(num(3)),
            SnapEvent::LeavePvs(num(7)),
            SnapEvent::Transition(num(3)),
            SnapEvent::Transition(num(3)),
            SnapEvent::Transition(num(3)),
            SnapEvent::EnterPvs(num(7)),
        ]
    );
}

#[test]
fn same_inputs_give_bit_identical_outputs() {
    let first = run_session();
    let second = run_session();
    assert_eq!(first.len(), second.len());
    for (a, b) in first.iter().zip(&second) {
        assert_eq!(a.prev_number, b.prev_number);
        assert_eq!(a.next_number, b.next_number);
        assert_eq!(a.fraction_bits, b.fraction_bits);
        assert_eq!(a.events, b.events);
        assert_eq!(a.predicted_origin_bits, b.predicted_origin_bits);
        assert_eq!(a.predicted_cmd_time_ms, b.predicted_cmd_time_ms);
        assert_eq!(a.decayed_error_bits, b.decayed_error_bits);
        assert_eq!(a.remote_bits, b.remote_bits);
        assert_eq!(a.replayed, b.replayed);
    }
}
