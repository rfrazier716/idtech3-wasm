// Jank/stutter detection for the browser shell (#219).
//
// The wasm module has no sub-millisecond clock: FrameInput
// carries integer milliseconds, and the virtual clock replaces
// even that in test rig builds. The shell is where
// performance.now() lives, where requestAnimationFrame
// intervals are observable, and where the synchronous
// storage.read_range host import will land (#168), so frame
// timing, phase timing, and storage-read attribution are
// measured here and nowhere else.
//
// Contract with the page frame loop (web/raw.html and
// web/raw-debug.html, the only callers):
//
//   const jank = createJankMonitor({ onEvent });
//   // once per animation frame, in order:
//   jank.beginFrame(now, inputQueueDepth);
//   ... drain input ...        jank.markPhase("drain");
//   ... step the engine ...    jank.markPhase("step");
//   ... execute requests ...   jank.markPhase("execute");
//   jank.endFrame();
//
// A frame's interval is only known when the next frame
// begins, so detection runs in beginFrame against the frame
// that just completed: the event carries that frame's phase
// timings, input queue depth, and storage reads, which are
// the work that caused the hitch. The event therefore
// surfaces one frame after the hitch, attributed to the
// frame that did the work.
//
// A storage read that lands inside a frame is attributed to
// that frame through recordStorageRead(); #168's read_range
// wrapper is the intended caller, and until it merges the
// only caller is the synthetic test hook. Reads recorded
// between frames attach to the next frame.
//
// On a jank frame the monitor emits exactly one structured
// event through onEvent and records it in a bounded ring, so
// the rage-shake bundle (#220) contains the jank history
// leading up to a report. Steady state allocates nothing
// beyond fixed-size ring writes: all rings and per-frame
// buffers are preallocated, the baseline median is recomputed
// into a scratch buffer at most every 60 frames, and event
// objects are built only on jank frames. Formatting happens
// only on jank frames (formatJankEvent).
//
// Ring accessors for the session-capture bundle (#220):
// events() returns retained jank events oldest first, and
// frameTimes() returns retained {frame, atMs, intervalMs}
// records oldest first. Both allocate on call, which is
// bundle time, never frame time.

/// Frames of history kept for baseline and previous-frame
/// context. At 60 fps this is five seconds.
export const JANK_FRAME_RING = 300;
/// Jank events retained for the session-capture bundle.
export const JANK_EVENT_RING = 64;
/// Storage reads attributed to a single frame; further reads
/// in the same frame are counted, not stored.
export const JANK_READS_PER_FRAME = 16;

const PHASE_SLOTS = 8;
const PREVIOUS_INTERVALS = 5;
const BASELINE_RECOMPUTE_FRAMES = 60;
const BASELINE_MIN_SAMPLES = 20;
/// Default minimum frames between console notifications.
/// One hitch episode records one event in the ring, so the
/// session-capture bundle keeps the full jank history; the
/// console is notified at most this often (about five
/// seconds at 60 fps), so loading and software rendering
/// cannot spam it.
const DEFAULT_COOLDOWN_FRAMES = 300;
/// An interval longer than this whose frame did almost no
/// work is a hidden tab, sleep, or debugger pause, not
/// engine jank. It is suppressed and kept out of the
/// baseline ring.
const HIDDEN_GAP_MS = 1000;

/// One storage read attributed to a frame. `pack` is the pack
/// identity as the storage layer names it; no file contents,
/// paths inside the pack, or credentials belong here.
/// @typedef {{pack: string, offset: number, bytes: number,
///   durationMs: number}} StorageReadSample

/// One jank event. Durations are milliseconds with
/// sub-millisecond resolution from performance.now().
/// @typedef {{frame: number, atMs: number, intervalMs: number,
///   budgetMs: number, baselineMs: number, workMs: number,
///   idleMs: number, classification: string,
///   previousIntervalsMs: number[],
///   phasesMs: Record<string, number>, inputQueueDepth: number,
///   storageReads: StorageReadSample[],
///   storageReadsDropped: number}} JankEvent

/// Classify a hitch frame so downstream analysis can separate
/// engine work and synchronous pack I/O from external OS,
/// compositor, or browser scheduler stalls.
export function classifyJank(intervalMs, workMs, storageReads) {
  let readMs = 0;
  for (let i = 0; i < storageReads.length; i++) {
    readMs += storageReads[i].durationMs;
  }
  if (readMs >= 8 || (intervalMs > 0 && readMs >= intervalMs * 0.25)) {
    return "storage_io";
  }
  if (intervalMs > 0 && workMs >= intervalMs * 0.5) {
    return "engine_work";
  }
  return "scheduler_jitter";
}

function readBuffer() {
  return {
    slots: Array.from({ length: JANK_READS_PER_FRAME }, () => ({
      pack: "", offset: 0, bytes: 0, durationMs: 0,
    })),
    count: 0,
    dropped: 0,
  };
}

function phaseBuffer() {
  return {
    slots: Array.from({ length: PHASE_SLOTS }, () => ({ name: "", ms: 0 })),
    count: 0,
  };
}

/// Create a monitor. Options:
///   now: () => ms, defaults to performance.now bound. Phase
///     durations are measured with it; frame intervals use
///     the timestamp handed to beginFrame.
///   onEvent: (event) => void, called once per jank frame.
///   warmupFrames: frames observed before events can fire
///     (boot and pack loading are not jank). Default 60.
///   minIntervalMs: absolute floor under the budget, so a
///     high-refresh display does not report noise.
///     Default 24.
///   cooldownFrames: minimum frames between onEvent
///     notifications. Ring recording is per hitch episode
///     and is not rate-limited. Default 300.
///   spikeFactor: interval over baseline that counts as a
///     spike even under two missed vsync intervals.
///     Default 1.75, so at a 16.7 ms baseline the budget is
///     about 29 ms; the two-missed-vsync rule (interval over
///     twice the baseline) is the outer bound. Tune from
///     data once events exist in the wild.
export function createJankMonitor(options = {}) {
  const now = options.now ?? (() => performance.now());
  const onEvent = options.onEvent ?? (() => {});
  // Extra listeners registered after construction (the
  // rage-shake capture auto-dump, #220). Called for every
  // recorded episode, not only console notifications: the
  // cooldown rate-limits the console, never detection.
  const listeners = [];
  const warmupFrames = options.warmupFrames ?? 60;
  const minIntervalMs = options.minIntervalMs ?? 24;
  const spikeFactor = options.spikeFactor ?? 1.75;
  const cooldownFrames = options.cooldownFrames ?? DEFAULT_COOLDOWN_FRAMES;

  const intervals = new Float64Array(JANK_FRAME_RING);
  const intervalAtMs = new Float64Array(JANK_FRAME_RING);
  const intervalFrame = new Float64Array(JANK_FRAME_RING);
  const intervalWorkMs = new Float64Array(JANK_FRAME_RING);
  const scratch = new Float64Array(JANK_FRAME_RING);
  let ringHead = 0; // next write
  let ringCount = 0;

  const eventRing = new Array(JANK_EVENT_RING).fill(null);
  let eventHead = 0;
  let eventCount = 0;

  let frame = 0;
  let inFrame = false;
  let frameBeginMs = 0;
  let phaseStartMs = 0;
  let inputQueueDepth = 0;
  const phases = phaseBuffer();
  // Reads land in `pendingReads` between frames and in
  // `frameReads` during one; beginFrame promotes pending.
  let pendingReads = readBuffer();
  let frameReads = readBuffer();

  // The last completed frame, awaiting its interval.
  let completed = null;
  const completedPhases = phaseBuffer();
  const completedReads = readBuffer();

  let baselineMs = 0;
  let framesSinceBaseline = BASELINE_RECOMPUTE_FRAMES;
  let framesSinceEvent = cooldownFrames;
  let previousFrameJank = false;

  function recomputeBaseline() {
    framesSinceBaseline = 0;
    if (ringCount < BASELINE_MIN_SAMPLES) return;
    scratch.set(intervals.subarray(0, ringCount));
    const sorted = scratch.subarray(0, ringCount).sort();
    const mid = ringCount >> 1;
    baselineMs = ringCount % 2
      ? sorted[mid]
      : (sorted[mid - 1] + sorted[mid]) / 2;
  }

  function emit(intervalMs, budgetMs, workMs, notify) {
    const previousIntervalsMs = [];
    const back = Math.min(PREVIOUS_INTERVALS, ringCount);
    for (let i = back; i >= 1; i--) {
      previousIntervalsMs.push(
        intervals[(ringHead - i + JANK_FRAME_RING) % JANK_FRAME_RING]);
    }
    const phasesMs = {};
    for (let i = 0; i < completedPhases.count; i++) {
      const slot = completedPhases.slots[i];
      phasesMs[slot.name] = (phasesMs[slot.name] ?? 0) + slot.ms;
    }
    const storageReads = [];
    for (let i = 0; i < completedReads.count; i++) {
      storageReads.push({ ...completedReads.slots[i] });
    }
    const idleMs = Math.max(0, intervalMs - workMs);
    const classification = classifyJank(intervalMs, workMs, storageReads);
    const event = {
      frame: completed.frame,
      atMs: completed.atMs,
      intervalMs,
      budgetMs,
      baselineMs,
      workMs,
      idleMs,
      classification,
      previousIntervalsMs,
      phasesMs,
      inputQueueDepth: completed.inputQueueDepth,
      storageReads,
      storageReadsDropped: completedReads.dropped,
    };
    eventRing[eventHead] = event;
    eventHead = (eventHead + 1) % JANK_EVENT_RING;
    if (eventCount < JANK_EVENT_RING) eventCount++;
    for (const listener of listeners) listener(event);
    if (notify) {
      framesSinceEvent = 0;
      onEvent(event);
    }
  }

  return {
    beginFrame(nowMs, queueDepth = 0) {
      frame++;
      framesSinceEvent++;
      // Judge the completed frame by the interval it caused.
      if (completed !== null) {
        const intervalMs = nowMs - completed.atMs;
        if (Number.isFinite(intervalMs) && intervalMs >= 0) {
          let workMs = 0;
          for (let i = 0; i < completedPhases.count; i++) {
            workMs += completedPhases.slots[i].ms;
          }
          const hiddenGap = intervalMs > HIDDEN_GAP_MS &&
            workMs < intervalMs / 4;
          if (hiddenGap) previousFrameJank = false;
          if (!hiddenGap) {
            if (framesSinceBaseline >= BASELINE_RECOMPUTE_FRAMES) {
              recomputeBaseline();
            }
            const budgetMs = Math.max(minIntervalMs,
              Math.min(2 * baselineMs, spikeFactor * baselineMs));
            const jank = baselineMs > 0 &&
              completed.frame > warmupFrames &&
              intervalMs > budgetMs;
            if (jank && !previousFrameJank) {
              emit(intervalMs, budgetMs, workMs,
                framesSinceEvent >= cooldownFrames);
            }
            previousFrameJank = jank;
            intervals[ringHead] = intervalMs;
            intervalAtMs[ringHead] = completed.atMs;
            intervalFrame[ringHead] = completed.frame;
            intervalWorkMs[ringHead] = workMs;
            ringHead = (ringHead + 1) % JANK_FRAME_RING;
            if (ringCount < JANK_FRAME_RING) ringCount++;
            framesSinceBaseline++;
          }
        }
        completed = null;
      }
      inFrame = true;
      frameBeginMs = nowMs;
      phaseStartMs = now();
      inputQueueDepth = queueDepth;
      phases.count = 0;
      const promoted = pendingReads;
      pendingReads = frameReads;
      frameReads = promoted;
      pendingReads.count = 0;
      pendingReads.dropped = 0;
    },

    markPhase(name) {
      if (!inFrame) return;
      const t = now();
      if (phases.count < PHASE_SLOTS) {
        const slot = phases.slots[phases.count++];
        slot.name = name;
        slot.ms = Math.max(0, t - phaseStartMs);
      }
      phaseStartMs = t;
    },

    recordStorageRead(sample) {
      const buffer = inFrame ? frameReads : pendingReads;
      if (buffer.count >= JANK_READS_PER_FRAME) {
        buffer.dropped++;
        return;
      }
      const slot = buffer.slots[buffer.count++];
      slot.pack = String(sample.pack ?? "");
      slot.offset = Number(sample.offset ?? 0);
      slot.bytes = Number(sample.bytes ?? 0);
      slot.durationMs = sample.durationMs ?? 0;
    },

    endFrame() {
      if (!inFrame) return;
      const tailMs = now() - phaseStartMs;
      if (tailMs > 0 && phases.count < PHASE_SLOTS) {
        const slot = phases.slots[phases.count++];
        slot.name = "tail";
        slot.ms = tailMs;
      }
      completedPhases.count = phases.count;
      for (let i = 0; i < phases.count; i++) {
        completedPhases.slots[i].name = phases.slots[i].name;
        completedPhases.slots[i].ms = phases.slots[i].ms;
      }
      completedReads.count = frameReads.count;
      completedReads.dropped = frameReads.dropped;
      for (let i = 0; i < frameReads.count; i++) {
        Object.assign(completedReads.slots[i], frameReads.slots[i]);
      }
      frameReads.count = 0;
      frameReads.dropped = 0;
      completed = { frame, atMs: frameBeginMs, inputQueueDepth };
      inFrame = false;
    },

    /// Register a listener called for every recorded jank
    /// episode. Returns an unsubscribe function.
    onEvent(listener) {
      listeners.push(listener);
      return () => {
        const at = listeners.indexOf(listener);
        if (at >= 0) listeners.splice(at, 1);
      };
    },

    /// Retained jank events, oldest first.
    events() {
      const out = [];
      for (let i = 0; i < eventCount; i++) {
        out.push(eventRing[
          (eventHead - eventCount + i + JANK_EVENT_RING) % JANK_EVENT_RING]);
      }
      return out;
    },

    /// Retained frame intervals, oldest first, as
    /// {frame, atMs, intervalMs, workMs} records.
    frameTimes() {
      const out = [];
      for (let i = 0; i < ringCount; i++) {
        const at = (ringHead - ringCount + i + JANK_FRAME_RING) %
          JANK_FRAME_RING;
        out.push({
          frame: intervalFrame[at],
          atMs: intervalAtMs[at],
          intervalMs: intervals[at],
          workMs: intervalWorkMs[at],
        });
      }
      return out;
    },

    /// Most recently recorded frame interval, or null before
    /// the second frame.
    lastFrame() {
      if (ringCount === 0) return null;
      const at = (ringHead - 1 + JANK_FRAME_RING) % JANK_FRAME_RING;
      return {
        frame: intervalFrame[at],
        atMs: intervalAtMs[at],
        intervalMs: intervals[at],
        workMs: intervalWorkMs[at],
      };
    },
  };
}

/// One structured console line for an event. The line names
/// the dominant phase and the longest storage read, so a
/// pasted console log is debuggable without the bundle.
export function formatJankEvent(event) {
  const ms = (value) => `${value.toFixed(1)}ms`;
  let dominant = "none";
  let dominantMs = -1;
  const phaseParts = [];
  for (const [name, value] of Object.entries(event.phasesMs)) {
    phaseParts.push(`${name}=${ms(value)}`);
    if (value > dominantMs) {
      dominant = name;
      dominantMs = value;
    }
  }
  let readPart = "reads=none";
  if (event.storageReads.length > 0) {
    let longest = event.storageReads[0];
    let totalBytes = 0;
    for (const read of event.storageReads) {
      totalBytes += read.bytes;
      if (read.durationMs > longest.durationMs) longest = read;
    }
    readPart = `reads=${event.storageReads.length}` +
      `/${totalBytes}B longest=${longest.pack}` +
      `@${longest.offset}+${longest.bytes}B/${ms(longest.durationMs)}`;
    if (event.storageReadsDropped > 0) {
      readPart += ` dropped=${event.storageReadsDropped}`;
    }
  }
  const previous = event.previousIntervalsMs
    .map((value) => value.toFixed(1)).join(",");
  const classPart = event.classification
    ? ` class=${event.classification} work=${ms(event.workMs ?? 0)} idle=${ms(event.idleMs ?? 0)}`
    : "";
  return `[jank] frame=${event.frame} interval=${ms(event.intervalMs)}` +
    ` budget=${ms(event.budgetMs)} baseline=${ms(event.baselineMs)}` +
    ` previous=[${previous}] phases=${phaseParts.join(",") || "none"}` +
    ` dominant=${dominant} inputQueue=${event.inputQueueDepth}` +
    ` ${readPart}${classPart}`;
}
