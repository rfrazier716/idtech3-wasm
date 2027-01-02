// The engine worker: the raw wasm module, its WebGL2 context on a
// transferred OffscreenCanvas, the OPFS pack handles, and the
// frame loop. The page (engine-client.js) keeps what only a
// document has; everything it posts here is plain data.
//
// Messages from the page:
//   init    { canvas, wasmUrl, mainTimeOrigin, size, ... }
//   input   { frame, size, dmaPos }  one drained page frame
//   unload  the page is going away: close the pack handles
// Messages to the page:
//   ready   the module is loaded and the frame loop is running
//   frame   { frames, presents, lastLog, requests, fatal }
//           the requests only the page can run, in order
//   error   { message }  a failure the page shows as the banner
//
// Latency: the page posts each input event the moment it
// arrives. The loop below takes whatever has been posted at the
// top of every frame, immediately before the step, so an event
// that reached the worker before the frame starts is in that
// frame. The only cost over the old single-thread loop is the
// one postMessage hop.
//
// A frame's time is the page's clock (main thread time origin),
// so event stamps from the page and the engine's frame time
// are in one timeline.
import { loadHost, attachBrowserHost, DOM_REQUEST_TYPES } from "./host.js";
import { createJankMonitor, formatJankEvent } from "./jank.js";
import { createCapture } from "./capture.js";

/// Fold one drained page frame into another, as the old page
/// loop folded frames the boot hold kept back.
export function mergeFrame(into, input) {
  if (!into) return input;
  into.nowMs = input.nowMs;
  into.hiddenMs += input.hiddenMs;
  into.gamepadsRevealed ||= input.gamepadsRevealed;
  into.events.push(...input.events);
  into.controllers = input.controllers;
  into.storage.push(...input.storage);
  into.random.push(...input.random);
  const progress = new Map(into.storageProgress.map((p) => [p.id, p]));
  for (const p of input.storageProgress) progress.set(p.id, p);
  into.storageProgress = [...progress.values()];
  return into;
}

/// Start the engine worker on this global. `extension` is how
/// the debug build adds its hooks without the product worker
/// carrying them (engine-worker-debug.js); the product passes
/// none. An extension may define:
///   onInit(init, engine)          after the module loads
///   onMessage(message, engine)    any message the core does
///                                 not know; may return a
///                                 promise
///   clock(engine)                 the frame time, if not real
///   hold(held, engine)            true keeps the frame back
///   observe(requests, engine)     the frame's requests, before
///                                 they run
///   settled(engine)               the frame's requests have
///                                 run, before its message
///   afterFrame(ran, engine)       false stops the loop
///   timerPacing: true             pace frames with a 16 ms timer, not
///                                 the worker's animation frame
///   persistenceFact: false        keep the storage persistence
///                                 fact out of the console
///   onReadRange(handle, offset, len, got)
///                                 each synchronous pack read
///   onFrameDone(info)             called after endFrame (debug telemetry)
///   captureEntries()              extra entries for capture bundles
///   takeExtra()                   a value to carry on the
///                                 next frame message
export function startEngineWorker(extension = null) {
  const scope = self;
  let engine = null;
  let pagePending = null;
  let size = null;
  let dmaPos = null;
  let held = null;
  // Gamepad state is level, not an event: a frame with no page
  // input repeats the last one the page sent.
  let controllers = null;
  let mainTimeOrigin = 0;
  const outbox = [];
  let frames = 0;
  let presents = 0;
  let lastLog = "";
  let menuActive = false;
  let stopped = false;
  // Jank monitor and rage-shake capture (#219/#220) live here,
  // with the frame loop, the log requests, the input stream and
  // the synchronous pack reads they attribute. The page owns
  // only the triggers (Enter five times, window.__rageShake)
  // and the download; bundles cross back as messages.
  let jank = null;
  let capture = null;
  let pendingShot = null;
  let useTimerPacing = extension?.timerPacing === true;

  const fail = (error) => {
    scope.postMessage({ type: "error", message: String(error?.stack ?? error?.message ?? error) });
  };

  // `at` is a worker performance.now() value; the frame loop
  // passes the animation frame's own timestamp, as the page
  // loop did, so frame times keep the display's cadence and
  // do not pick up this thread's scheduling jitter.
  const realClock = (at = performance.now()) =>
    Math.floor(at + performance.timeOrigin - mainTimeOrigin);

  // The page's measure of the canvas; until it has sent one, a
  // default no layout could contradict.
  const sizeSource = () => size ?? { width: 300, height: 150, scaleMilli: 1000 };

  async function boot(init) {
    mainTimeOrigin = init.mainTimeOrigin ?? performance.timeOrigin;
    size = init.size ?? null;
    if (init.timerPacing === false) useTimerPacing = false;
    const canvas = init.canvas;
    jank = createJankMonitor({
      onEvent: (event) => {
        const line = formatJankEvent(event);
        capture?.recordConsole(line, frames);
        console.log(line);
      },
    });
    capture = createCapture({
      jank,
      // The drawing buffer is not preserved: park the request
      // and fulfill it in runFrame right after the frame's
      // requests execute, while the buffer holds the frame.
      screenshot: () => new Promise((resolve) => {
        pendingShot = resolve;
        setTimeout(() => {
          if (pendingShot === resolve) { pendingShot = null; resolve(null); }
        }, 2000);
      }),
      facts: () => {
        const gl = engine?.browserHost.gl?.();
        const debugInfo = gl?.getExtension?.("WEBGL_debug_renderer_info");
        return {
          userAgent: scope.navigator?.userAgent ?? null,
          canvas: [canvas.width, canvas.height],
          gpuRenderer: debugInfo
            ? gl.getParameter(debugInfo.UNMASKED_RENDERER_WEBGL) : null,
          gpuVendor: debugInfo
            ? gl.getParameter(debugInfo.UNMASKED_VENDOR_WEBGL) : null,
          frames,
          presents,
          build: "raw host shell; no build identifier is stamped " +
            "into the page yet",
          map: "not available in the shell",
        };
      },
      extraEntries: () => extension?.captureEntries?.() ?? [],
      onAutoBundle: (bundle) => {
        const copy = bundle.bytes.slice();
        scope.postMessage(
          { type: "rageShakeAutoBundle", filename: bundle.filename,
            reason: bundle.reason, manifest: bundle.manifest, bytes: copy },
          [copy.buffer]);
      },
      // Human/auto-download bundles cross to the page, which
      // owns the download; api bundles return in the reply.
      download: (filename, bytes) => {
        const copy = bytes.slice();
        scope.postMessage(
          { type: "rageShakeBundle", filename, bytes: copy },
          [copy.buffer]);
      },
    });
    const browserHost = attachBrowserHost(canvas, {
      onLog: (text) => {
        capture.recordConsole(text, frames);
        console.log(text);
      },
      // A worker has no window or document: the page owns those
      // legs and these stubs stop the host reaching for globals.
      window: { devicePixelRatio: 1 },
      document: { hidden: false },
      navigator: scope.navigator,
      persistenceFact: extension?.persistenceFact !== false,
      now: realClock,
      sizeSource,
      forward: {
        types: DOM_REQUEST_TYPES,
        send: (request) => outbox.push(request),
      },
      onPresent: () => {
        if (!pendingShot) return;
        const resolve = pendingShot;
        pendingShot = null;
        captureFramePng().then(resolve, () => resolve(null));
      },
    });
    const storage = browserHost.storage;
    let host = null;
    host = await loadHost(init.wasmUrl, {
      clock: { now_ms: () => realClock() >>> 0 },
      storage: {
        // The module's synchronous pack read: a fresh view of
        // its memory for this call (growth detaches old ones).
        read_range(handle, offset, ptr, len) {
          const started = performance.now();
          const dst = new Uint8Array(host.memory.buffer, ptr, len);
          const got = storage.readRange(handle, offset, dst);
          // Real storage-read attribution (#219 via #168): the
          // read names its pack handle, offset, size, duration.
          jank?.recordStorageRead({
            pack: `handle-${handle}`, offset,
            bytes: got > 0 ? got : len,
            durationMs: performance.now() - started,
          });
          extension?.onReadRange?.(handle, offset, len, got);
          return got;
        },
      },
    });
    host.setGlImports(browserHost.glImports(host.memory));
    engine = { host, browserHost, canvas, runFrame, frames: () => frames, setFrames: (n) => { frames = n; } };
    await extension?.onInit?.(init, engine);
    scope.postMessage({ type: "ready" });
    loop();
  }

  /// One frame: the page's input posted so far, the worker's
  /// own legs (storage, random, GL context facts), one step,
  /// and the step's requests. Returns false while the
  /// extension holds the frame back.
  async function runFrame(now = realClock()) {
    jank?.beginFrame(performance.now(),
      pagePending?.events?.length ?? 0);
    const own = engine.browserHost.drainFrame(now);
    const page = pagePending;
    pagePending = null;
    if (page) controllers = page.controllers;
    const merged = {
      nowMs: own.nowMs,
      hiddenMs: page?.hiddenMs ?? 0,
      gamepadsRevealed: page?.gamepadsRevealed ?? false,
      events: [...(page?.events ?? []), ...own.events],
      controllers: controllers ?? own.controllers,
      storage: own.storage,
      storageProgress: own.storageProgress,
      random: own.random,
    };
    held = mergeFrame(held, merged);
    if (extension?.hold?.(held, engine)) {
      jank?.endFrame();
      return false;
    }
    const input = held;
    held = null;
    capture?.recordInput(frames + 1, input.events);
    jank?.markPhase("drain");
    if (dmaPos !== null) engine.host.noteDma(dmaPos);
    engine.host.queueFrame(input);
    frames++;
    const requests = engine.host.takeRequests();
    let fatal = null;
    let logCount = 0;
    for (const request of requests) {
      if (request.type === "Log") {
        logCount++;
        lastLog = request.text;
        // The page hides its loading line from here on; a frame
        // can carry more logs after this one, so it is a flag.
        if (request.text.includes("main menu active")) menuActive = true;
      }
      if (request.type === "Fatal") fatal = request.fault;
    }
    jank?.markPhase("step");
    extension?.observe?.(requests, engine);
    await engine.browserHost.executeRequests(requests);
    jank?.markPhase("execute");
    if (pendingShot) {
      const resolve = pendingShot;
      pendingShot = null;
      canvasShot().then(resolve, () => resolve(null));
    }
    jank?.endFrame();
    presents = engine.browserHost.presentCount();
    extension?.onFrameDone?.({
      engine,
      frames,
      presents,
      jankFrame: jank?.lastFrame?.() ?? null,
      requestsCount: requests.length,
      logCount,
    });
    extension?.settled?.(engine);
    const transfer = [];
    for (const request of outbox) {
      if (request.type === "SubmitAudio" && request.samples?.buffer) {
        transfer.push(request.samples.buffer);
      }
    }
    scope.postMessage({
      type: "frame",
      frames,
      presents,
      lastLog,
      menuActive,
      requests: outbox.splice(0),
      fatal,
      extra: extension?.takeExtra?.() ?? null,
    }, transfer);
    return true;
  }

  function captureFramePng() {
    const gl = engine?.browserHost?.gl?.();
    const canvas = engine?.canvas;
    if (gl && canvas && canvas.width > 0 && canvas.height > 0 &&
        typeof gl.readPixels === "function") {
      try {
        const w = canvas.width;
        const h = canvas.height;
        const pixels = new Uint8Array(w * h * 4);
        const prevFb = gl.getParameter(gl.FRAMEBUFFER_BINDING);
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        gl.readPixels(0, 0, w, h, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
        gl.bindFramebuffer(gl.FRAMEBUFFER, prevFb);
        // WebGL rows are bottom-to-top; flip vertically for PNG.
        const copy = new OffscreenCanvas(w, h);
        const ctx = copy.getContext("2d");
        const img = ctx.createImageData(w, h);
        const rowBytes = w * 4;
        for (let y = 0; y < h; y++) {
          const src = (h - 1 - y) * rowBytes;
          img.data.set(pixels.subarray(src, src + rowBytes), y * rowBytes);
        }
        ctx.putImageData(img, 0, 0);
        return Promise.race([
          copy.convertToBlob({ type: "image/png" }),
          new Promise((resolve) => setTimeout(() => resolve(null), 5000)),
        ]).then((blob) => blob ? new Uint8Array(blob.arrayBuffer()) : null)
          .then(null, () => null);
      } catch {
        // Fall through to bitmap capture.
      }
    }
    return canvasShot();
  }

  async function canvasShot() {
    const canvas = engine?.canvas;
    if (!canvas?.transferToImageBitmap) return null;
    // Snapshot the drawn frame as a bitmap, then encode from a
    // 2d canvas: convertToBlob on the WebGL canvas itself can
    // stall the worker thread under software GL.
    const bitmap = canvas.transferToImageBitmap();
    const copy = new OffscreenCanvas(bitmap.width, bitmap.height);
    copy.getContext("2d").drawImage(bitmap, 0, 0);
    bitmap.close?.();
    const blob = await Promise.race([
      copy.convertToBlob({ type: "image/png" }),
      new Promise((resolve) => setTimeout(() => resolve(null), 5000)),
    ]);
    return blob ? new Uint8Array(await blob.arrayBuffer()) : null;
  }

  function loop() {
    const raf = !useTimerPacing && scope.requestAnimationFrame
      ? (fn) => scope.requestAnimationFrame(fn)
      : (fn) => setTimeout(() => fn(performance.now()), 16);
    const tick = async (at) => {
      if (stopped) return;
      try {
        const now = extension?.clock?.(engine) ?? realClock(at);
        const ran = await runFrame(now);
        if ((extension?.afterFrame?.(ran, engine) ?? true) === false) return;
      } catch (error) {
        fail(error);
        return;
      }
      raf(tick);
    };
    raf(tick);
  }

  scope.onmessage = (event) => {
    const message = event.data;
    (async () => {
      switch (message.type) {
        case "init":
          await boot(message);
          return;
        case "input":
          pagePending = mergeFrame(pagePending, message.frame);
          if (message.size) size = message.size;
          if (message.dmaPos !== null && message.dmaPos !== undefined) dmaPos = message.dmaPos;
          return;
        case "rageShake": {
          const reply = (fields, transfer = []) =>
            scope.postMessage(
              { type: "reply", seq: message.seq, ...fields }, transfer);
          if (message.action === "trigger") {
            let bundle;
            try {
              bundle = await capture.trigger(
                message.reason ?? "api", message.note);
            } catch (error) {
              reply({ error: String(error?.message ?? error) });
              return;
            }
            // A copy crosses; the retained bundle stays whole
            // for stats and any later pull.
            const bytes = bundle.bytes.slice();
            reply({ bundle: { filename: bundle.filename,
              reason: bundle.reason, note: bundle.note,
              manifest: bundle.manifest, bytes } },
              [bytes.buffer]);
          } else if (message.action === "setAutoJank") {
            reply({ autoJank: capture.setAutoJank(message.config ?? {}) });
          } else if (message.action === "stats") {
            reply({ stats: capture.stats() });
          } else {
            throw new Error(`rageShake: unknown action ${message.action}`);
          }
          return;
        }
        case "unload":
          stopped = true;
          engine?.browserHost.storage?.closeAll?.();
          return;
        default:
          if (!(await extension?.onMessage?.(message, engine, scope))) {
            throw new Error(`engine worker: unknown message ${message.type}`);
          }
      }
    })().catch(fail);
  };
  scope.onerror = (event) => fail(event?.message ?? event);
  scope.onunhandledrejection = (event) => fail(event?.reason ?? event);
}
