// Debug build engine worker (tools/build.sh --debug installs it
// as engine-worker.js beside the harness-feature module). It
// carries what the product worker must not: the startup
// commands, the boot gate, manual stepping on a synthetic clock,
// the probe, and capture of the console log, storage writes and
// screenshots, which ride each frame message back to
// raw-debug.html. Never deploy it.
import { startEngineWorker } from "./engine-worker-core.js";

let manual = false;
let stepMs = 16;
let harnessGate = false;
// Optional bounded per-frame engine telemetry ring for jank-hunt
// runs (?telemetry=1). Off by default so normal harness runs pay
// zero per-frame probe cost.
const TELEMETRY_RING = 300;
let telemetryEnabled = false;
const telemetryRing = new Array(TELEMETRY_RING).fill(null);
let telemetryHead = 0;
let telemetryCount = 0;
let prevIoReads = 0;
let prevIoBytes = 0;
let prevIoDownloads = 0;
// Gate state: fetch ids issued by the first step, and whether
// the gate has released (it arms once, for the boot pack set
// only; later fetches never hold stepping).
const pendingFetches = new Set();
let stepped = false;
let gateReleased = true;
let booted = false;
// What the next frame message carries to the page.
let extra = { logs: [], files: [], bootedAt: null };

// Pack reads the module made, from the page's side of the
// import: what the engine asked the shell to serve. Packs are
// named by their Fetch request, sized by its Pack completion.
// `packBytesResident` counts archive bytes that crossed the
// storage path as a Bytes value instead of a handle: zero.
const io = {
  reads: 0, bytes: 0, longest: 0, failed: 0,
  packBytesResident: 0, packCompletions: 0, bootReads: null,
  packDownloads: 0, packDownloadBytes: 0,
  byPack: {},
};
// Network requests for packs, counted where the executor makes
// them (it takes globalThis.fetch when it is created, after
// this runs): a warm start from storage makes none.
const realFetch = self.fetch.bind(self);
self.fetch = (...args) => {
  const url = String(args[0]?.url ?? args[0]);
  const started = realFetch(...args);
  if (/\.pk3(\?|$)/.test(url)) {
    io.packDownloads++;
    started.then((response) => {
      io.packDownloadBytes += Number(response.headers.get("content-length") ?? 0);
    }, () => {});
  }
  return started;
};
const fetchPath = new Map();
const handlePath = new Map();
function ioPack(handle) {
  const name = handlePath.get(handle) ?? `handle-${handle}`;
  return (io.byPack[name] ??= { reads: 0, bytes: 0, longest: 0, size: null });
}

function capture(request) {
  if (request.kind === "Write") {
    extra.files.push({ op: "write", path: request.path, bytes: Uint8Array.from(request.bytes ?? []) });
  } else if (request.kind === "Append") {
    extra.files.push({ op: "append", path: request.path, bytes: Uint8Array.from(request.bytes ?? []) });
  } else if (request.kind === "Delete") {
    extra.files.push({ op: "delete", path: request.path });
  }
}

function probeWithIo(engine) {
  const probe = engine.host.probe();
  return probe && { ...probe, io: structuredClone(io) };
}

startEngineWorker({
  persistenceFact: false,
  // Free-running harness frames are paced by a timer: in Firefox
  // a worker's animation frame leaves some scene captures with
  // a brighter sky, run to run (renderer-scenes oa_shouse-*),
  // which the main-thread loop never did. Timer pacing renders
  // the 56 scenes identically, three runs in a row.
  timerPacing: true,
  onReadRange(handle, offset, len, got) {
    io.reads++;
    const pack = ioPack(handle);
    pack.reads++;
    if (got < 0) { io.failed++; return; }
    io.bytes += got;
    pack.bytes += got;
    io.longest = Math.max(io.longest, got);
    pack.longest = Math.max(pack.longest, got);
  },
  onInit(init, engine) {
    manual = init.manual === true;
    stepMs = init.stepMs ?? 16;
    telemetryEnabled = init.telemetry === true;
    // Manual stepping implies the gate: the driver's first
    // step must find the packs mounted and the UI loaded.
    harnessGate = init.gate === true || manual;
    gateReleased = !harnessGate;
    if (init.exec) engine.host.queueCommand(init.exec);
  },
  onFrameDone({ engine, frames, presents, jankFrame, requestsCount, logCount }) {
    if (!telemetryEnabled) return;
    const raw = engine.host.probe();
    const p = raw && typeof raw === "object" ? raw : null;
    const readsDelta = io.reads - prevIoReads;
    const bytesDelta = io.bytes - prevIoBytes;
    const downloadsDelta = io.packDownloads - prevIoDownloads;
    prevIoReads = io.reads;
    prevIoBytes = io.bytes;
    prevIoDownloads = io.packDownloads;
    const sample = {
      frame: frames,
      presents,
      intervalMs: jankFrame?.intervalMs ?? null,
      workMs: jankFrame?.workMs ?? null,
      requests: requestsCount,
      logs: logCount,
      ioReads: readsDelta,
      ioBytes: bytesDelta,
      ioDownloads: downloadsDelta,
      state: p?.state ?? null,
      map: p?.map ?? null,
      menu: p?.menu ?? null,
      server: p?.server ?? null,
      heapBytes: p?.heap_bytes ?? null,
      packOpenBytes: p?.pack_open_bytes ?? null,
      packDirBytes: p?.pack_dir_bytes ?? null,
      snapNum: p?.snap?.num ?? null,
      snapTime: p?.snap?.time ?? null,
      entities: p?.snap?.entities ?? null,
      health: p?.player?.health ?? null,
      weapon: p?.player?.weapon ?? null,
      origin: p?.player?.origin ?? null,
    };
    telemetryRing[telemetryHead] = sample;
    telemetryHead = (telemetryHead + 1) % TELEMETRY_RING;
    if (telemetryCount < TELEMETRY_RING) telemetryCount++;
  },
  captureEntries() {
    if (!telemetryEnabled || telemetryCount === 0) return [];
    const lines = new Array(telemetryCount);
    for (let i = 0; i < telemetryCount; i++) {
      const idx = (telemetryHead - telemetryCount + i + TELEMETRY_RING) %
        TELEMETRY_RING;
      lines[i] = JSON.stringify(telemetryRing[idx]);
    }
    return [{ name: "engine.jsonl", data: lines.join("\n") + "\n" }];
  },
  // Manual frame k runs at k * step_ms (a frame the gate holds
  // does not count), so nothing in a run depends on wall time.
  clock(engine) {
    return manual ? (engine.frames() + 1) * stepMs : undefined;
  },
  hold(held) {
    for (const done of held.storage) {
      const path = fetchPath.get(done.id);
      if (path === undefined) continue;
      const value = done.result?.value;
      if (value?.type === "Pack") {
        handlePath.set(value.handle, path);
        ioPack(value.handle).size = value.sizeBytes;
        io.packCompletions++;
      } else if (value?.type === "Bytes") {
        io.packBytesResident += value.bytes?.length ?? 0;
      }
      fetchPath.delete(done.id);
    }
    if (!gateReleased && stepped && pendingFetches.size > 0) {
      const settled = new Set(held.storage.map((c) => c.id));
      if ([...pendingFetches].some((id) => !settled.has(id))) return true;
      gateReleased = true;
      pendingFetches.clear();
    }
    return false;
  },
  observe(requests) {
    stepped = true;
    for (const request of requests) {
      if (request.type === "Storage") {
        if (!gateReleased && request.request?.kind === "Fetch") {
          pendingFetches.add(request.request.id);
        }
        if (request.request?.kind === "Fetch" && request.request?.class === "PackCache") {
          fetchPath.set(request.request.id, request.request.path);
        }
        capture(request.request);
      }
      if (request.type === "Log") extra.logs.push(request.text);
    }
  },
  // Booted: the gate has released and the step after it
  // (packs mounted, UI loaded, startup commands run) is done.
  // Said on that frame's own message.
  settled(engine) {
    if (gateReleased && !booted && engine.frames() >= 2) {
      booted = true;
      io.bootReads = { reads: io.reads, bytes: io.bytes, longest: io.longest };
      extra.bootedAt = engine.frames();
    }
  },
  // Manual mode stops its own loop at boot; a driver steps.
  afterFrame() {
    return !(manual && booted);
  },
  takeExtra() {
    const out = extra;
    extra = { logs: [], files: [], bootedAt: null };
    return out;
  },
  async onMessage(message, engine, scope) {
    switch (message.type) {
      case "exec":
        engine.host.queueCommand(message.line);
        return true;
      case "probe":
        scope.postMessage({ type: "reply", seq: message.seq, probe: probeWithIo(engine) });
        return true;
      case "step": {
        // n frames on the synthetic clock; the page's input for
        // the first is already posted ahead of this message.
        for (let i = 0; i < message.n; i++) {
          await engine.runFrame((engine.frames() + 1) * stepMs);
        }
        scope.postMessage({ type: "reply", seq: message.seq, probe: probeWithIo(engine) });
        return true;
      }
      default:
        return false;
    }
  },
});
