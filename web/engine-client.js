// Main-thread half of the engine worker. The engine runs in a
// dedicated worker (engine-worker.js) that owns the WebGL2
// context on a transferred OffscreenCanvas, the OPFS pack
// handles, and the frame loop. This side keeps what only a
// page has: keyboard, mouse, pointer lock, fullscreen,
// gamepads, IME, clipboard, resize, and the AudioContext.
//
// Both sides run the same attachBrowserHost (host.js) with
// different legs:
//   page:   input events queue here and are posted to the
//           worker as they arrive, so the worker's next frame
//           takes them: no frame of latency is added, only
//           one postMessage hop. A page frame also posts, to
//           carry gamepad state, the DPR poll and hidden time.
//   worker: requests the page owns (DOM_REQUEST_TYPES) come
//           back in the worker's frame messages and run here,
//           in order, through the same executor as before.
// Nothing here is reachable by the engine except through
// FrameInput events and HostRequests.
import { attachBrowserHost } from "./host.js";
import { attachEnterTrigger } from "./capture.js";

/// Start the engine worker on `canvas`. Options:
///   workerUrl, wasmUrl   worker script and engine module
///   hostOptions          merged into the page's attachBrowserHost
///   init                 extra fields for the worker's init
///   autoFlush            post input as it arrives (default
///                        true; a driver that steps by hand
///                        turns it off with setAutoFlush(false)
///                        and posts with flush())
///   onMessage(message)   worker messages, after the requests
///                        they carry have run
///   onError(error)       a worker or message failure
/// Returns { worker, browserHost, flush, call, post, size,
/// setAutoFlush }.
export function startEngine(canvas, options = {}) {
  if (typeof canvas.transferControlToOffscreen !== "function" ||
      typeof Worker === "undefined") {
    throw new Error(
      "This browser cannot run the engine: it needs a Web Worker with an OffscreenCanvas WebGL2 context.");
  }
  let autoFlush = options.autoFlush ?? true;
  const offscreen = canvas.transferControlToOffscreen();
  const worker = new Worker(options.workerUrl ?? "./engine-worker.js", { type: "module" });

  let size = null;
  let scheduled = false;
  function scheduleFlush() {
    if (!autoFlush || scheduled) return;
    scheduled = true;
    queueMicrotask(() => {
      scheduled = false;
      flush();
    });
  }
  const browserHost = attachBrowserHost(canvas, {
    ...(options.hostOptions ?? {}),
    // No storage here: packs and user files are the worker's.
    storage: null,
    // The canvas now belongs to the worker; its backing store
    // follows the size measured here.
    applySize: (next) => {
      const changed = !size || next.width !== size.width ||
        next.height !== size.height || next.scaleMilli !== size.scaleMilli;
      size = next;
      if (changed) scheduleFlush();
    },
    onQueued: scheduleFlush,
    onDmaPosition: scheduleFlush,
  });

  /// The input the worker's next frame takes: the queued
  /// events, gamepads, hidden time, the measured size, and the
  /// audio device's play position (the engine mixes ahead of it).
  function buildInput(now) {
    const audio = browserHost.audioOutput();
    return {
      type: "input",
      frame: browserHost.drainFrame(now),
      size,
      dmaPos: audio?.dmaPosition ? audio.dmaPosition().dmaPos : null,
    };
  }
  function flush(now = performance.now()) {
    worker.postMessage(buildInput(Math.floor(now)));
  }

  // Rage-shake (#220): rings and bundle assembly live in the
  // worker; this side owns the Enter trigger, the note prompt
  // and the download, and caches bundles for automation.
  let lastBundle = null;
  const autoBundles = [];
  const MAX_AUTO_BUNDLES = 64;
  let prompting = false;
  function downloadBundle(filename, bytes) {
    const url = URL.createObjectURL(
      new Blob([bytes], { type: "application/zip" }));
    const link = document.createElement("a");
    link.href = url;
    link.download = filename;
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 10000);
  }
  const rageShake = {
    async trigger(reason = "api", note) {
      const reply = await call(
        { type: "rageShake", action: "trigger", reason, note });
      if (reply.error) throw new Error(reply.error);
      lastBundle = reply.bundle ?? lastBundle;
      return lastBundle;
    },
    setAutoJank: (config) =>
      call({ type: "rageShake", action: "setAutoJank", config })
        .then((reply) => reply.autoJank),
    stats: () => call({ type: "rageShake", action: "stats" })
      .then((reply) => reply.stats),
    lastBundle: () => lastBundle,
    takeAutoBundles: () => autoBundles.splice(0),
    autoBundleCount: () => autoBundles.length,
  };
  if (options.rageShake !== false && globalThis.addEventListener) {
    attachEnterTrigger(globalThis, () => {
      // The note is asked on the page at trigger time; the
      // rings freeze in the worker when the message lands, so
      // the bundle includes the seconds spent typing it.
      let note;
      if (options.promptNote) {
        prompting = true;
        try { note = options.promptNote() ?? undefined; }
        finally { prompting = false; }
      }
      rageShake.trigger("enter-x5", note);
    }, { isPrompting: () => prompting });
  }

  let sequence = 0;
  const waiting = new Map();
  /// Post a message and resolve with the worker's reply (the
  /// message carrying the same seq), after the requests that
  /// reply carries have run.
  function call(message, transfer = []) {
    const seq = ++sequence;
    return new Promise((resolve) => {
      waiting.set(seq, resolve);
      worker.postMessage({ ...message, seq }, transfer);
    });
  }

  // One chain: messages act in arrival order, and the requests
  // of one frame finish before the next frame's are started.
  let chain = Promise.resolve();
  worker.onmessage = (event) => {
    const message = event.data;
    chain = chain.then(async () => {
      if (message.type === "rageShakeAutoBundle") {
        const bundle = { filename: message.filename,
          reason: message.reason, manifest: message.manifest,
          bytes: message.bytes };
        lastBundle = bundle;
        if (autoBundles.length >= MAX_AUTO_BUNDLES) autoBundles.shift();
        autoBundles.push(bundle);
        options.onAutoBundle?.(bundle);
        return;
      }
      if (message.type === "rageShakeBundle") {
        lastBundle = { filename: message.filename,
          bytes: message.bytes };
        downloadBundle(message.filename, message.bytes);
        return;
      }
      if (message.requests?.length) {
        await browserHost.executeRequests(message.requests);
      }
      options.onMessage?.(message);
      if (message.seq !== undefined) {
        waiting.get(message.seq)?.(message);
        waiting.delete(message.seq);
      }
    }).catch((error) => options.onError?.(error));
  };
  worker.onerror = (event) => {
    options.onError?.(new Error(event.message || "engine worker failed to start"));
  };
  worker.onmessageerror = () => options.onError?.(new Error("engine worker message could not be read"));

  worker.postMessage({
    type: "init",
    canvas: offscreen,
    wasmUrl: new URL(options.wasmUrl ?? "./host_web.wasm", globalThis.location.href).href,
    mainTimeOrigin: performance.timeOrigin,
    size,
    ...(options.init ?? {}),
  }, [offscreen]);

  // Release the pack handles when the page goes away, so the
  // next tab (or this one, reloaded) can open them.
  globalThis.addEventListener?.("pagehide", () => worker.postMessage({ type: "unload" }));

  // The page frame: carries gamepad state, the DPR poll and
  // hidden time even when no event arrived.
  const tick = (now) => {
    if (autoFlush) flush(now);
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return {
    worker,
    browserHost,
    rageShake,
    flush,
    buildInput,
    call,
    post: (message, transfer) => worker.postMessage(message, transfer),
    size: () => size,
    setAutoFlush: (on) => { autoFlush = on; },
  };
}
