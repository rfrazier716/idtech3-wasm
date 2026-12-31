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

// Scaffold only: every case is still a fill point, so the fakes and
// codec are unused until the fill. The fill deletes this allow.
#![allow(dead_code)]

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
    let d = [
        old.origin[0] - new.origin[0],
        old.origin[1] - new.origin[1],
        old.origin[2] - new.origin[2],
    ];
    (dist2(old.origin, new.origin) > 0.01).then_some(d)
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

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn no_snapshot_yet_gives_no_window_and_no_events() {
    // Empty host: advance returns Ok(None), no events, processed 0.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn first_snapshot_resets_and_enters_every_entity() {
    // One snapshot with entities 3 and 7: events Reset{1}, EnterPvs(3),
    // EnterPvs(7) in snapshot order; window prev 1, next None,
    // fraction 0.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn interpolates_between_prev_and_next_with_clamped_fraction() {
    // Snapshots at 1000 and 1050, render 1025: window prev 1 next 2,
    // fraction 0.5; the window's interpolate of entity 3's decoded
    // trajectories is the midpoint; render 990 gives fraction 0.0.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn transition_reports_leave_enter_and_carry_over() {
    // Snap 1 has {3, 7}, snap 2 has {7, 9}; render reaches 2's time:
    // LeavePvs(3), then Transition(7), EnterPvs(9) in snap 2's order;
    // is_present(3) false afterwards.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn teleport_epoch_change_stops_interpolation() {
    // Entity 7's epoch toggles between snap 1 and 2: Teleport(7) when
    // snap 2 becomes next, interpolates(7) false, interpolates of an
    // unchanged entity true; player epoch toggle gives PlayerTeleport
    // and player_interpolates false.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn session_epoch_change_resets_everything() {
    // Snap 2 carries SNAP_RESTART: Reset{2} and EnterPvs for each of
    // its entities, no Transition or LeavePvs from snap 1.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn dropped_snapshots_are_skipped_and_slow_frames_consume_several() {
    // Snapshots 1..5 arrive at once, 3 dropped, render past 5's time:
    // window prev 5; events for 2, 4, 5 transitions in order; 3 is
    // never read again (host gets count does not grow on re-advance).
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn backwards_time_and_numbers_are_errors_and_change_nothing() {
    // A next snapshot earlier than prev: TimeWentBackwards, timeline
    // equal to its clone from before the call. Entity number past CAP
    // (SnapshotTimeline<8>): EntityOutOfRange. Two entities keyed 7:
    // DuplicateEntity(7).
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline::advance"]
fn closure_error_leaves_timeline_unchanged_and_redelivers() {
    // on_event fails on the second event: Err(Caller), timeline equal
    // to its pre-call clone; the next advance with an infallible sink
    // delivers the full event list once.
    todo!()
}

// ---- Prediction replay ----

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn replays_only_unacknowledged_cmds() {
    // Authoritative cmd time 1016, cmds at 1008, 1016, 1024, 1032:
    // only 1024 and 1032 run (replayed 2, stepper.steps 2), predicted
    // cmd time 1032, origin authoritative + 16 forward.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn reconciles_from_saved_state_within_tolerance() {
    // Frame 1 predicts cmds 1..4. Server acknowledges cmd 2 with an
    // origin 0.5 off the saved one: start Cached{2}, replayed only the
    // cmds after 2 that are new or still unacknowledged, no new
    // error beyond visible threshold handling.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn unacceptable_error_snaps_to_authoritative() {
    // Same, but 5 units off: unacceptable true, start Authoritative,
    // every unacknowledged cmd replayed, new_error Some(displacement),
    // and a later frame finds no stale cached state from before the
    // snap.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn smooth_decay_converges_after_a_correction() {
    // After an unacceptable snap with error e at error_time t:
    // decayed_error(t) == e, (t + 50) == e / 2 with Linear 100,
    // (t + 100) == 0; a second error before decay ends is added to
    // the decayed residual.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn exhausted_history_predicts_authoritative_unreplayed() {
    // cmd_history 4 and the authoritative time older than the oldest
    // held cmd: history_exhausted, replayed 0, predicted == auth.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn step_error_leaves_buffer_unchanged() {
    // Stepper fail_at 1 during a 3-cmd replay: Err(GameErr), and
    // predicted(), error() and the next frame's cache start equal the
    // pre-call state.
    todo!()
}

#[test]
#[ignore = "fill: PredictionBuffer::predict"]
fn two_independent_buffers_predict_player_and_vehicle() {
    // A PredictionBuffer<Player> and a PredictionBuffer<Vehicle> over
    // the same host and cmds, different step closures: each replays
    // and caches on its own; resetting one leaves the other.
    todo!()
}

// ---- Events across server and client ----

#[test]
#[ignore = "fill: PredictableEventRing"]
fn predicted_and_authoritative_events_fire_once() {
    // Server ring pushes [jump, land]; the game codes sequence and the
    // two newest into P_EVENT_SEQ/P_EVENTS. Client predicted ring
    // pushes the same two in its step. Client: from_latest on decoded
    // words; drain the predicted ring for effects; mispredicted
    // yields nothing; a differing authoritative event yields exactly
    // that one correction.
    todo!()
}

// ---- End to end and determinism ----

#[test]
#[ignore = "fill: SnapshotTimeline, PredictionBuffer"]
fn session_plays_snapshots_and_prediction_end_to_end() {
    // 20 frames at 16 ms over snapshots every 50 ms with two remotes
    // (one teleports once, one leaves and re-enters) and a cmd every
    // frame: every frame's window is ordered prev <= render, events
    // match a hand-built expected list, remote positions are the
    // linear interpolation, predicted origin equals the authoritative
    // origin plus unacknowledged forward motion.
    todo!()
}

#[test]
#[ignore = "fill: SnapshotTimeline, PredictionBuffer, Trajectory"]
fn same_inputs_give_bit_identical_outputs() {
    // Run the end-to-end session twice from fresh state: every
    // window fraction, interpolated position, event, predicted state
    // and decayed error compares equal by to_bits.
    todo!()
}
