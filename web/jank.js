// Jank/stutter detection for the browser shell (#219).
//
// The wasm module has no sub-millisecond clock: FrameInput
// carries integer milliseconds, and the virtual clock replaces
// even that in harness builds. The shell is where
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
// A storage read that lands inside a frame is attributed to
// that frame through recordStorageRead(); #168's read_range
// wrapper is the intended caller, and until it merges the
// only caller is the synthetic test hook. Reads recorded
// between frames attach to the next frame, named as such by
// their timestamp.
//
// On a jank frame the monitor emits exactly one structured
// event through onEvent and records it in a bounded ring, so
// the rage-shake bundle (#220) contains the jank history
// leading up to a report. Steady state allocates nothing
// beyond fixed-size ring writes; event formatting happens
// only on jank frames (formatJankEvent).

/// Frames of history kept for baseline and previous-frame
/// context. At 60 fps this is four seconds.
export const JANK_FRAME_RING = 240;
/// Jank events retained for the session-capture bundle.
export const JANK_EVENT_RING = 64;
/// Storage reads attributed to a single frame; further reads
/// in the same frame are counted, not stored.
export const JANK_READS_PER_FRAME = 16;

/// One storage read attributed to a frame. `pack` is the pack
/// identity as the storage layer names it; no file contents,
/// paths inside the pack, or credentials belong here.
/// @typedef {{pack: string, offset: number, bytes: number,
///   durationMs: number}} StorageReadSample

/// One jank event. Durations are milliseconds with
/// sub-millisecond resolution from performance.now().
/// @typedef {{frame: number, atMs: number, intervalMs: number,
///   budgetMs: number, baselineMs: number,
///   previousIntervalsMs: number[],
///   phasesMs: Record<string, number>, inputQueueDepth: number,
///   storageReads: StorageReadSample[],
///   storageReadsDropped: number}} JankEvent

/// Create a monitor. Options:
///   now: () => ms, defaults to performance.now bound.
///   onEvent: (event) => void, called once per jank frame.
///   warmupFrames: frames observed before events can fire
///     (boot and pack loading are not jank).
///   minIntervalMs: absolute floor under the budget, so a
///     high-refresh display does not report noise.
///   spikeFactor: interval over baseline that counts as a
///     spike even under two missed vsync intervals.
/// Executor: fill the detector to the issue's design
/// (interval longer than two missed vsync intervals against
/// the rolling baseline, or a spike against that baseline),
/// with a cooldown so one hitch episode emits one event, and
/// suppression for hidden-tab gaps.
export function createJankMonitor(options = {}) {
  throw new Error("createJankMonitor: scaffold, not yet implemented");
}

/// One structured console line for an event. The line names
/// the dominant phase and the longest storage read, so a
/// pasted console log is debuggable without the bundle.
export function formatJankEvent(event) {
  throw new Error("formatJankEvent: scaffold, not yet implemented");
}
