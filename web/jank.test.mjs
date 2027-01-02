// Node tests for the shell jank monitor (web/jank.js, #219).
// Standalone: node --test web/jank.test.mjs
// tools/build-host-web.sh runs this beside host.test.mjs.

import assert from "node:assert/strict";
import { test } from "node:test";

import {
  JANK_EVENT_RING,
  JANK_FRAME_RING,
  JANK_READS_PER_FRAME,
  createJankMonitor,
  formatJankEvent,
} from "./jank.js";

// A fake clock the test advances by hand. Frame intervals
// come from beginFrame timestamps; phase durations come from
// the same clock through the monitor's now().
function rig(options = {}) {
  let t = 0;
  const events = [];
  const monitor = createJankMonitor({
    now: () => t,
    onEvent: (event) => events.push(event),
    warmupFrames: 30,
    cooldownFrames: 30,
    ...options,
  });
  // One frame: begin at the current clock, run `work` (which
  // advances the clock and may record reads), mark phases,
  // end, then idle until the next frame is due after
  // `intervalMs` from this frame's begin.
  function frame(intervalMs = 16.7, work = null, queueDepth = 0) {
    const begin = t;
    monitor.beginFrame(begin, queueDepth);
    t += 1;
    monitor.markPhase("drain");
    if (work) work((ms) => { t += ms; });
    monitor.markPhase("step");
    t += 1;
    monitor.markPhase("execute");
    monitor.endFrame();
    t = Math.max(t, begin + intervalMs);
  }
  function steady(frames, intervalMs = 16.7) {
    for (let i = 0; i < frames; i++) frame(intervalMs);
  }
  return { monitor, events, frame, steady, advance: (ms) => { t += ms; } };
}

test("steady 60 fps produces no events", () => {
  const { monitor, events, steady } = rig();
  steady(JANK_FRAME_RING + 1);
  assert.equal(events.length, 0);
  assert.equal(monitor.events().length, 0);
  assert.equal(monitor.frameTimes().length, JANK_FRAME_RING);
});

test("synthetic long frame emits exactly one event naming the read", () => {
  const { monitor, events, frame, steady } = rig();
  steady(90);
  // The synthetic storage read: 40 ms inside the step phase,
  // so the frame interval stretches to about 50 ms.
  frame(50, (advance) => {
    advance(40);
    monitor.recordStorageRead({
      pack: "pak0.pk3", offset: 1048576, bytes: 65536, durationMs: 40,
    });
  }, 3);
  steady(30);
  assert.equal(events.length, 1);
  const event = events[0];
  assert.ok(event.intervalMs > 49 && event.intervalMs < 51);
  assert.ok(event.budgetMs < event.intervalMs);
  assert.ok(Math.abs(event.baselineMs - 16.7) < 0.1);
  assert.equal(event.previousIntervalsMs.length, 5);
  assert.ok(event.phasesMs.step >= 40);
  assert.equal(event.inputQueueDepth, 3);
  assert.deepEqual(event.storageReads, [{
    pack: "pak0.pk3", offset: 1048576, bytes: 65536, durationMs: 40,
  }]);
  assert.equal(event.storageReadsDropped, 0);
  const line = formatJankEvent(event);
  assert.match(line, /^\[jank\] frame=\d+ interval=50\.0ms/);
  assert.match(line, /dominant=step/);
  assert.match(line, /longest=pak0\.pk3@1048576\+65536B\/40\.0ms/);
  assert.match(line, /inputQueue=3/);
});

test("recurring long frames rate-limit the console, not the ring", () => {
  const { monitor, events, frame, steady } =
    rig({ cooldownFrames: 300 });
  steady(90);
  for (let i = 0; i < 40; i++) {
    frame(50);
    steady(3);
  }
  // One console notification inside the cooldown window, but
  // every hitch episode is recorded for the capture bundle.
  assert.equal(events.length, 1);
  assert.equal(monitor.events().length, 40);
});

test("consecutive long frames are one episode, one event", () => {
  const { events, frame, steady } = rig();
  steady(90);
  for (let i = 0; i < 10; i++) frame(50);
  steady(30);
  assert.equal(events.length, 1);
  // A later, separate hitch after recovery reports again.
  frame(50);
  steady(30);
  assert.equal(events.length, 2);
});

test("warmup frames never report", () => {
  const { events, frame, steady } = rig();
  for (let i = 0; i < 25; i++) frame(80);
  steady(90);
  assert.equal(events.length, 0);
});

test("hidden-tab gap with no work is suppressed and unrecorded", () => {
  const { monitor, events, frame, steady, advance } = rig();
  steady(90);
  const before = monitor.frameTimes().length;
  frame(16.7);
  advance(5000); // tab hidden: rAF pauses, no frame work
  steady(30);
  assert.equal(events.length, 0);
  const times = monitor.frameTimes();
  assert.ok(times.every((record) => record.intervalMs < 1000));
  assert.ok(times.length >= before);
});

test("long frame caused by work still reports past the gap rule", () => {
  const { events, frame, steady } = rig();
  steady(90);
  // A 1.4 s step: phase work explains the interval, so the
  // hidden-gap suppression must not swallow it.
  frame(1500, (advance) => advance(1400));
  steady(5);
  assert.equal(events.length, 1);
  assert.ok(events[0].phasesMs.step >= 1400);
});

test("read cap stores the first reads and counts the rest", () => {
  const { monitor, events, frame, steady } = rig();
  steady(90);
  frame(60, () => {
    for (let i = 0; i < JANK_READS_PER_FRAME + 4; i++) {
      monitor.recordStorageRead({
        pack: `pak${i}.pk3`, offset: i, bytes: 10, durationMs: i,
      });
    }
  });
  steady(5);
  assert.equal(events.length, 1);
  assert.equal(events[0].storageReads.length, JANK_READS_PER_FRAME);
  assert.equal(events[0].storageReadsDropped, 4);
  assert.match(formatJankEvent(events[0]), /dropped=4/);
});

test("reads between frames attach to the next frame", () => {
  const { monitor, events, frame, steady } = rig();
  steady(90);
  monitor.recordStorageRead({
    pack: "pak1.pk3", offset: 0, bytes: 128, durationMs: 5,
  });
  frame(60);
  steady(5);
  assert.equal(events.length, 1);
  assert.equal(events[0].storageReads.length, 1);
  assert.equal(events[0].storageReads[0].pack, "pak1.pk3");
});

test("event ring wraps and keeps the newest events", () => {
  const { monitor, events, frame, steady } = rig({ cooldownFrames: 3 });
  steady(90);
  for (let i = 0; i < JANK_EVENT_RING + 6; i++) {
    frame(50);
    steady(3);
  }
  assert.equal(events.length, JANK_EVENT_RING + 6);
  const retained = monitor.events();
  assert.equal(retained.length, JANK_EVENT_RING);
  assert.equal(retained[0].frame, events[6].frame);
  assert.equal(retained.at(-1).frame, events.at(-1).frame);
});

test("frameTimes are chronological after the ring wraps", () => {
  const { monitor, steady } = rig();
  steady(JANK_FRAME_RING + 50);
  const times = monitor.frameTimes();
  assert.equal(times.length, JANK_FRAME_RING);
  for (let i = 1; i < times.length; i++) {
    assert.ok(times[i].frame > times[i - 1].frame);
    assert.ok(times[i].atMs > times[i - 1].atMs);
  }
});

test("format names phases and the absence of reads", () => {
  const line = formatJankEvent({
    frame: 7,
    atMs: 100,
    intervalMs: 44.25,
    budgetMs: 29.2,
    baselineMs: 16.7,
    workMs: 32.3,
    idleMs: 11.95,
    classification: "engine_work",
    previousIntervalsMs: [16.7, 16.6],
    phasesMs: { drain: 0.2, step: 30.1, execute: 2.0 },
    inputQueueDepth: 0,
    storageReads: [],
    storageReadsDropped: 0,
  });
  assert.match(line, /interval=44\.3ms budget=29\.2ms baseline=16\.7ms/);
  assert.match(line, /previous=\[16\.7,16\.6\]/);
  assert.match(line, /dominant=step/);
  assert.match(line, /reads=none/);
  assert.match(line, /class=engine_work work=32\.3ms idle=11\.9ms/);
});

test("jank ring holds 5 seconds at 60 fps and classifies cause", () => {
  assert.equal(JANK_FRAME_RING, 300);
  const { monitor, events, frame, steady } = rig({ cooldownFrames: 3 });
  steady(90);
  // External scheduler stall: long interval, almost no work.
  frame(60);
  steady(10);
  assert.equal(events.at(-1).classification, "scheduler_jitter");
  assert.ok(events.at(-1).idleMs > 40);
  // Engine work stall: phase work explains most of the interval.
  frame(60, (advance) => advance(45));
  steady(10);
  assert.equal(events.at(-1).classification, "engine_work");
  assert.ok(events.at(-1).workMs >= 45);
  // Storage I/O stall: synchronous pack read dominates.
  frame(60, (advance) => {
    advance(12);
    monitor.recordStorageRead({
      pack: "handle-1", offset: 0, bytes: 4096, durationMs: 12,
    });
  });
  steady(5);
  assert.equal(events.at(-1).classification, "storage_io");
  assert.ok(monitor.lastFrame().workMs >= 0);
});
