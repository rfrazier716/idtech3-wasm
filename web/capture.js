// Rage-shake session capture (#220).
//
// Always-on bounded rings (console lines, input events) plus the jank
// monitor's frame-time and jank-event rings, frozen on trigger into a
// local zip bundle. Triggers are deliberately plural and all funnel into
// one entry point, because capture must be fireable by a human who feels
// jank, by a console command, and by automation that detects it:
//
//   - Enter pressed five times inside a rolling 2000 ms window
//     (Generals web muscle memory; key repeat excluded, other keys do
//     not reset, presses while typing in text entry do not count)
//   - the `rageshake` console command (no shell path exists today;
//     the engine console never surfaces command text to the shell, so
//     this trigger is named as a gap until a host request carries it)
//   - capture.trigger(reason, note?) called programmatically, exposed
//     on the page as window.__rageShake.trigger for automation
//   - auto-dump on jank events, off by default, enabled and rate
//     limited through capture.setAutoJank(...) so a scripted match
//     (for example cbot automation) can dump a bundle per hitch
//     without a human present; automation pulls bundle bytes through
//     lastBundle() instead of relying on browser downloads
//
// The bundle is local only: a stored-entry zip built here, downloaded
// or handed to the caller, never uploaded. No pack bytes, no
// credentials. Ring memory is bounded by construction and reported by
// stats() so the bound is measured, not asserted.
//
// Contract:
//
//   createCapture(options) -> capture
//     options.jank        the #219 monitor (events(), frameTimes(),
//                         onEvent(fn) listener registration)
//     options.now         () -> ms clock (performance.now in shell)
//     options.screenshot  () -> Promise<Uint8Array|null> PNG bytes
//     options.facts       () -> object of build/browser/GPU/game facts
//     options.download    (filename, bytes) -> void, human path only
//     options.promptNote  () -> string|null, asked after freeze on
//                         human triggers, never on api/jank-auto
//
//   capture.recordConsole(line[, frame])
//   capture.recordInput(frame, events)
//   capture.trigger(reason, note?) -> Promise<bundle>
//     bundle = { filename, bytes, reason, note, manifest }
//   capture.setAutoJank({ enabled, cooldownMs, download })
//   capture.lastBundle() -> bundle|null
//   capture.stats() -> { consoleLines, inputEvents, bundles, bytes }
//   capture.attachEnterTrigger(target) -> detach()
//
// Zip: stored entries with CRC32, no compression dependency. Entries:
// manifest.json, console.log, input.json, frames.json, jank.json,
// screenshot.png (when capture succeeded), note.txt.

/// Console lines retained. Engine boot plus minutes of play
/// at a few lines a second fits; a chatty subsystem evicts
/// its own oldest lines, never grows memory.
export const CAPTURE_CONSOLE_RING = 2000;
/// Input events retained. Mouse motion dominates; at a
/// few hundred events a second this is tens of seconds of
/// dense input and minutes of ordinary play.
export const CAPTURE_INPUT_RING = 8192;
/// Rolling window for the Enter-five-times trigger.
export const CAPTURE_ENTER_WINDOW_MS = 2000;
export const CAPTURE_ENTER_PRESSES = 5;
/// Default minimum spacing between auto-dumped bundles.
export const CAPTURE_AUTO_COOLDOWN_MS = 10000;
/// Sliding window for the auto-dump maxPerMinute cap.
export const CAPTURE_AUTO_WINDOW_MS = 60000;

const HUMAN_REASONS = new Set(["enter-x5", "console", "human"]);
const textEncoder = new TextEncoder();

function ring(capacity) {
  return { slots: new Array(capacity).fill(null), head: 0, count: 0,
    capacity };
}
function ringPush(r, value) {
  const evicted = r.count === r.capacity ? r.slots[r.head] : null;
  r.slots[r.head] = value;
  r.head = (r.head + 1) % r.capacity;
  if (r.count < r.capacity) r.count++;
  return evicted;
}
function ringSnapshot(r) {
  const out = new Array(r.count);
  for (let i = 0; i < r.count; i++) {
    out[i] = r.slots[(r.head - r.count + i + r.capacity) % r.capacity];
  }
  return out;
}

// CRC32 (IEEE, the zip polynomial), table built once.
const CRC_TABLE = (() => {
  const table = new Uint32Array(256);
  for (let n = 0; n < 256; n++) {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    table[n] = c >>> 0;
  }
  return table;
})();

/// Enter-five-times detector, standalone so the page can run
/// it while the capture rings live in the engine worker
/// (#220 after #168): the page owns keydown, the worker owns
/// the frame loop. onTrigger fires once per five presses.
export function attachEnterTrigger(target, onTrigger, options = {}) {
  const now = options.now ?? (() => performance.now());
  const presses = [];
  const onKeyDown = (event) => {
    if (event.key !== "Enter" && event.code !== "Enter" &&
        event.code !== "NumpadEnter") return;
    if (event.repeat || event.isComposing ||
        event.keyCode === 229 || options.isPrompting?.()) return;
    if (isTextEntry(event.target) ||
        isTextEntry(target.ownerDocument?.activeElement ??
          globalThis.document?.activeElement)) return;
    const t = now();
    presses.push(t);
    while (presses.length &&
        t - presses[0] > CAPTURE_ENTER_WINDOW_MS) presses.shift();
    if (presses.length >= CAPTURE_ENTER_PRESSES) {
      presses.length = 0;
      onTrigger();
    }
  };
  target.addEventListener("keydown", onKeyDown);
  return () => target.removeEventListener("keydown", onKeyDown);
}

/// Input events cross the worker boundary with BigInt fields
/// (timestamps, masks); the bundle is JSON, so widen them to
/// numbers where exact, strings where not.
function jsonSafe(value) {
  if (typeof value === "bigint") {
    return value <= BigInt(Number.MAX_SAFE_INTEGER) &&
      value >= BigInt(Number.MIN_SAFE_INTEGER)
      ? Number(value) : value.toString();
  }
  if (Array.isArray(value)) return value.map(jsonSafe);
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value).map(([k, v]) => [k, jsonSafe(v)]));
  }
  return value;
}

export function crc32(bytes) {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i++) {
    crc = CRC_TABLE[(crc ^ bytes[i]) & 0xff] ^ (crc >>> 8);
  }
  return (crc ^ 0xffffffff) >>> 0;
}

/// Stored-entry zip: entries are {name, data} with data a
/// Uint8Array or string. Fixed DOS timestamp (1980-01-01)
/// so identical contents produce identical bytes.
export function zipStored(entries) {
  const prepared = entries.map((entry) => ({
    name: textEncoder.encode(entry.name),
    data: typeof entry.data === "string"
      ? textEncoder.encode(entry.data) : entry.data,
  }));
  let size = 22;
  for (const e of prepared) size += 30 + e.name.length + e.data.length +
    46 + e.name.length;
  const out = new Uint8Array(size);
  const view = new DataView(out.buffer);
  let at = 0;
  const central = [];
  for (const e of prepared) {
    const crc = crc32(e.data);
    central.push({ ...e, crc, offset: at });
    view.setUint32(at, 0x04034b50, true);
    view.setUint16(at + 4, 20, true); // version needed
    view.setUint16(at + 6, 0x0800, true); // UTF-8 names
    view.setUint16(at + 8, 0, true); // stored
    view.setUint16(at + 10, 0, true); // time
    view.setUint16(at + 12, 0x21, true); // 1980-01-01
    view.setUint32(at + 14, crc, true);
    view.setUint32(at + 18, e.data.length, true);
    view.setUint32(at + 22, e.data.length, true);
    view.setUint16(at + 26, e.name.length, true);
    view.setUint16(at + 28, 0, true);
    at += 30;
    out.set(e.name, at); at += e.name.length;
    out.set(e.data, at); at += e.data.length;
  }
  const centralStart = at;
  for (const e of central) {
    view.setUint32(at, 0x02014b50, true);
    view.setUint16(at + 4, 20, true);
    view.setUint16(at + 6, 20, true);
    view.setUint16(at + 8, 0x0800, true);
    view.setUint16(at + 10, 0, true);
    view.setUint16(at + 12, 0, true);
    view.setUint16(at + 14, 0x21, true);
    view.setUint32(at + 16, e.crc, true);
    view.setUint32(at + 20, e.data.length, true);
    view.setUint32(at + 24, e.data.length, true);
    view.setUint16(at + 28, e.name.length, true);
    view.setUint32(at + 42, e.offset, true);
    at += 46;
    out.set(e.name, at); at += e.name.length;
  }
  view.setUint32(at, 0x06054b50, true);
  view.setUint16(at + 8, central.length, true);
  view.setUint16(at + 10, central.length, true);
  view.setUint32(at + 12, at - centralStart, true);
  view.setUint32(at + 16, centralStart, true);
  return out;
}

function isTextEntry(node) {
  if (!node || typeof node !== "object") return false;
  const tag = node.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
    return true;
  }
  if (node.isContentEditable) return true;
  return typeof node.closest === "function" &&
    node.closest("input, textarea, select, [contenteditable]") !== null;
}

export function createCapture(options = {}) {
  const now = options.now ?? (() => performance.now());
  const wallNow = options.wallNow ?? (() => Date.now());
  const jank = options.jank ?? null;
  const consoleRing = ring(CAPTURE_CONSOLE_RING);
  const inputRing = ring(CAPTURE_INPUT_RING);
  let consoleBytes = 0;
  let currentFrame = 0;
  let bundles = 0;
  let last = null;
  let inFlight = null;
  let prompting = false;
  const auto = { enabled: false, cooldownMs: CAPTURE_AUTO_COOLDOWN_MS,
    maxPerMinute: 0, download: false, lastAtMs: -Infinity,
    recentAtMs: [] };

  async function doTrigger(reason, note, extra) {
    // Freeze first: snapshot every ring synchronously, so
    // work after this point (screenshot, note prompt) can
    // never mutate what the bundle claims happened.
    const frozenAtMs = now();
    const consoleLines = ringSnapshot(consoleRing);
    const inputEvents = ringSnapshot(inputRing);
    const frames = jank?.frameTimes?.() ?? [];
    const jankEvents = jank?.events?.() ?? [];
    let screenshot = null;
    try {
      screenshot = await options.screenshot?.() ?? null;
    } catch {
      screenshot = null;
    }
    let finalNote = note ?? null;
    if (finalNote === null && HUMAN_REASONS.has(reason) &&
        options.promptNote) {
      prompting = true;
      try {
        finalNote = options.promptNote() ?? null;
      } finally {
        prompting = false;
      }
    }
    const capturedAt = new Date(wallNow()).toISOString();
    const manifest = {
      version: 1,
      kind: "rage-shake",
      reason,
      capturedAt,
      capturedAtMs: frozenAtMs,
      frame: currentFrame,
      note: finalNote,
      facts: options.facts?.() ?? {},
      counts: {
        consoleLines: consoleLines.length,
        inputEvents: inputEvents.length,
        frames: frames.length,
        jankEvents: jankEvents.length,
        screenshot: screenshot !== null,
      },
      capacities: {
        consoleLines: CAPTURE_CONSOLE_RING,
        inputEvents: CAPTURE_INPUT_RING,
      },
      gaps: [
        "demo/input replay segment is not captured; input.json is " +
          "the raw event stream, not a replayable demo",
        "pack checksums are not in the bundle; storage reads " +
          "name the pack handle, not its path",
      ],
      ...(extra ?? {}),
    };
    const consoleText = consoleLines
      .map((l) => `[frame ${l.frame} +${l.atMs.toFixed(1)}ms] ${l.line}`)
      .join("\n") + (consoleLines.length ? "\n" : "");
    const entries = [
      { name: "manifest.json",
        data: JSON.stringify(manifest, null, 2) + "\n" },
      { name: "console.log", data: consoleText },
      { name: "input.json", data: JSON.stringify(inputEvents) + "\n" },
      { name: "frames.json", data: JSON.stringify(frames) + "\n" },
      { name: "jank.json", data: JSON.stringify(jankEvents, null, 2) +
        "\n" },
    ];
    if (screenshot !== null) {
      entries.push({ name: "screenshot.png", data: screenshot });
    }
    const extraEntries = options.extraEntries?.() ?? [];
    for (const entry of extraEntries) {
      if (entry?.name && entry.data !== undefined) entries.push(entry);
    }
    entries.push({ name: "note.txt",
      data: finalNote ? finalNote + "\n" : "" });
    const bytes = zipStored(entries);
    const stamp = capturedAt.replace(/[:.]/g, "-");
    const filename = `rageshake-${stamp}-${reason}.zip`;
    const bundle = { filename, bytes, reason, note: finalNote, manifest };
    bundles++;
    last = bundle;
    if (reason === "jank-auto") options.onAutoBundle?.(bundle);
    const shouldDownload = HUMAN_REASONS.has(reason) ||
      (reason === "jank-auto" && auto.download);
    if (shouldDownload) options.download?.(filename, bytes);
    return bundle;
  }

  function startTrigger(reason, note, extra) {
    if (inFlight) return inFlight;
    inFlight = doTrigger(reason, note, extra).finally(() => {
      inFlight = null;
    });
    return inFlight;
  }

  const capture = {
    recordConsole(line, frame) {
      const text = String(line);
      const evicted = ringPush(consoleRing, {
        frame: frame ?? currentFrame, atMs: now(), line: text,
      });
      consoleBytes += text.length * 2;
      if (evicted) consoleBytes -= evicted.line.length * 2;
    },

    recordInput(frame, events) {
      currentFrame = frame;
      if (!events?.length) return;
      const atMs = now();
      for (const event of events) {
        ringPush(inputRing, { frame, atMs, event: jsonSafe(event) });
      }
    },

    trigger(reason = "api", note) {
      return startTrigger(reason, note);
    },

    setAutoJank(config = {}) {
      if (config.enabled !== undefined) auto.enabled = !!config.enabled;
      if (config.cooldownMs !== undefined) {
        auto.cooldownMs = Math.max(0, config.cooldownMs);
      }
      if (config.maxPerMinute !== undefined) {
        auto.maxPerMinute = Math.max(0, Math.floor(config.maxPerMinute));
      }
      if (config.download !== undefined) auto.download = !!config.download;
      return { enabled: auto.enabled, cooldownMs: auto.cooldownMs,
        maxPerMinute: auto.maxPerMinute, download: auto.download };
    },

    lastBundle() {
      return last;
    },

    stats() {
      return {
        consoleLines: consoleRing.count,
        inputEvents: inputRing.count,
        bundles,
        // Retained-memory estimate: console text as UTF-16,
        // input records at a fixed per-event allowance, plus
        // the one retained bundle. Capacities are the bound.
        bytes: consoleBytes + inputRing.count * 96 +
          (last ? last.bytes.length : 0),
        capacities: {
          consoleLines: CAPTURE_CONSOLE_RING,
          inputEvents: CAPTURE_INPUT_RING,
        },
        autoJank: { enabled: auto.enabled,
          cooldownMs: auto.cooldownMs, maxPerMinute: auto.maxPerMinute,
          download: auto.download },
      };
    },

    attachEnterTrigger(target) {
      return attachEnterTrigger(target,
        () => capture.trigger("enter-x5"),
        { now, isPrompting: () => prompting });
    },
  };

  // Auto-dump: subscribe once; the handler is a flag check
  // and a clock read on jank frames only, never per frame.
  jank?.onEvent?.((event) => {
    if (!auto.enabled) return;
    const t = now();
    if (t - auto.lastAtMs < auto.cooldownMs) return;
    if (auto.maxPerMinute > 0) {
      while (auto.recentAtMs.length &&
          t - auto.recentAtMs[0] >= CAPTURE_AUTO_WINDOW_MS) {
        auto.recentAtMs.shift();
      }
      if (auto.recentAtMs.length >= auto.maxPerMinute) return;
      auto.recentAtMs.push(t);
    }
    auto.lastAtMs = t;
    // The firing event is already in the jank ring the
    // bundle snapshots; name it in the manifest too.
    startTrigger("jank-auto", undefined, { jankEvent: event });
  });

  return capture;
}
