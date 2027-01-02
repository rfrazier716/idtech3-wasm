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
///   onBoot(ctx)                   before attachBrowserHost
///   onInit(init, engine)          after the module loads
///   onLog(text, frames)           each engine log line
///   onPresent(engine)             synchronously inside Present
///   onFrameBegin(queueDepth)      start of runFrame
///   onInput(frame, events)        drained input events
///   onPhase(name)                 frame phase boundary
///   onFrameEnd()                  end of frame work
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
///   onReadRange(handle, offset, len, got, durationMs)
///                                 each synchronous pack read
///   onFrameDone(info)             called after endFrame (debug telemetry)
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
    extension?.onBoot?.({
      canvas,
      scope,
      engine: () => engine,
      frames: () => frames,
      presents: () => presents,
    });
    const browserHost = attachBrowserHost(canvas, {
      onLog: (text) => {
        extension?.onLog?.(text, frames);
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
      onPresent: extension?.onPresent
        ? () => extension.onPresent(engine)
        : undefined,
    });
    const storage = browserHost.storage;
    const observeRead = extension?.onReadRange;
    let host = null;
    host = await loadHost(init.wasmUrl, {
      clock: { now_ms: () => realClock() >>> 0 },
      storage: {
        // The module's synchronous pack read: a fresh view of
        // its memory for this call (growth detaches old ones).
        read_range(handle, offset, ptr, len) {
          const started = observeRead ? performance.now() : 0;
          const dst = new Uint8Array(host.memory.buffer, ptr, len);
          const got = storage.readRange(handle, offset, dst);
          if (observeRead) {
            observeRead(handle, offset, len, got, performance.now() - started);
          }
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
    extension?.onFrameBegin?.(pagePending?.events?.length ?? 0);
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
      extension?.onFrameEnd?.();
      return false;
    }
    const input = held;
    held = null;
    extension?.onInput?.(frames + 1, input.events);
    extension?.onPhase?.("drain");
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
    extension?.onPhase?.("step");
    extension?.observe?.(requests, engine);
    await engine.browserHost.executeRequests(requests);
    extension?.onPhase?.("execute");
    extension?.onFrameEnd?.();
    presents = engine.browserHost.presentCount();
    extension?.onFrameDone?.({
      engine,
      frames,
      presents,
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
