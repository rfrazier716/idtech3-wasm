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
// Gate state: fetch ids issued by the first step, and whether
// the gate has released (it arms once, for the boot pack set
// only; later fetches never hold stepping).
const pendingFetches = new Set();
let stepped = false;
let gateReleased = true;
let booted = false;
// What the next frame message carries to the page.
let extra = { logs: [], files: [], bootedAt: null };

function capture(request) {
  if (request.kind === "Write") {
    extra.files.push({ op: "write", path: request.path, bytes: Uint8Array.from(request.bytes ?? []) });
  } else if (request.kind === "Append") {
    extra.files.push({ op: "append", path: request.path, bytes: Uint8Array.from(request.bytes ?? []) });
  } else if (request.kind === "Delete") {
    extra.files.push({ op: "delete", path: request.path });
  }
}

startEngineWorker({
  persistenceFact: false,
  // Free-running harness frames are paced by a timer: in Firefox
  // a worker's animation frame leaves some scene captures with
  // a brighter sky, run to run (renderer-scenes oa_shouse-*),
  // which the main-thread loop never did. Timer pacing renders
  // the 56 scenes identically, three runs in a row.
  timerPacing: true,
  onInit(init, engine) {
    manual = init.manual === true;
    stepMs = init.stepMs ?? 16;
    // Manual stepping implies the gate: the driver's first
    // step must find the packs mounted and the UI loaded.
    harnessGate = init.gate === true || manual;
    gateReleased = !harnessGate;
    if (init.exec) engine.host.queueCommand(init.exec);
  },
  // Manual frame k runs at k * step_ms (a frame the gate holds
  // does not count), so nothing in a run depends on wall time.
  clock(engine) {
    return manual ? (engine.frames() + 1) * stepMs : undefined;
  },
  hold(held) {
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
        scope.postMessage({ type: "reply", seq: message.seq, probe: engine.host.probe() });
        return true;
      case "step": {
        // n frames on the synthetic clock; the page's input for
        // the first is already posted ahead of this message.
        for (let i = 0; i < message.n; i++) {
          await engine.runFrame((engine.frames() + 1) * stepMs);
        }
        scope.postMessage({ type: "reply", seq: message.seq, probe: engine.host.probe() });
        return true;
      }
      default:
        return false;
    }
  },
});
