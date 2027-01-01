// Node round-trip test for the E1 host module through the
// hand-written shell (web/host.js). Build first with
// tools/build-host-web.sh, which runs this test; standalone:
//   node --test web/host.test.mjs
// The wasm path comes from IDT3_HOST_WASM, defaulting to
// dist-host/host_web.wasm relative to the repo root.

import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";

import { loadHost } from "./host.js";

const wasmPath =
  process.env.IDT3_HOST_WASM ??
  new URL("../dist-host/host_web.wasm", import.meta.url);

async function load() {
  return loadHost(await readFile(wasmPath));
}

test("abi version is 1", async () => {
  const host = await load();
  assert.equal(host.abiVersion, 1);
});

test("alloc at align 64 round-trips bytes through memory", async () => {
  const host = await load();
  const ptr = host.alloc(100, 64);
  assert.equal(ptr % 64, 0);
  const written = new Uint8Array(100).map((_, i) => (i * 37) & 0xff);
  new Uint8Array(host.memory.buffer, ptr, 100).set(written);
  const read = new Uint8Array(host.memory.buffer, ptr, 100);
  assert.deepEqual([...read], [...written]);
  host.free(ptr, 100, 64);
  // The freed block is reusable at the same alignment.
  const again = host.alloc(100, 64);
  assert.equal(again % 64, 0);
  host.free(again, 100, 64);
});

test("queued keys drain as one frame, then the queue is empty", async () => {
  const host = await load();
  host.queueKey(97, true, false, 16);
  host.queueKey(97, false, false, 32);
  host.queueKey(98, true, false, 48);
  assert.equal(host.drainFrame(50), 3);
  assert.equal(host.drainFrame(66), 0);
  assert.equal(host.dropped(), 0);
  host.destroy();
});

test("raw entry step settles init then queued input", async () => {
  const host = await load();
  assert.ok(host.stepEngine(0) > 0);
  host.queueKey(97, true, false, 16);
  assert.ok(host.stepEngine(50) > 0);
  assert.equal(host.engineRest(), 0);
  host.destroy();
  assert.equal(host.stepEngine(66), 0);
});

test("two instances are independent, destroy releases the handle", async () => {
  const first = await load();
  const second = await load();
  first.queueKey(97, true, false, 16);
  // The event lives on first's handle only.
  assert.equal(second.drainFrame(50), 0);
  assert.equal(first.drainFrame(50), 1);
  first.destroy();
  second.destroy();
  // After destroy the handle is null: queue is a no-op and
  // drain and dropped return 0. Destroy is idempotent.
  first.queueKey(97, true, false, 16);
  assert.equal(first.drainFrame(66), 0);
  assert.equal(first.dropped(), 0);
  first.destroy();
});

import { audioLatencySeconds, createMumbleOffer, OutputRing } from "./host.js";

test("a repaint of the output ring replaces, never appends", () => {
  const ring = new OutputRing(64, 1);
  const read = (frames) => {
    const out = [new Float32Array(frames)];
    ring.read(out);
    return [...out[0]];
  };
  ring.write(4, [1, 2, 3, 4]);
  assert.deepEqual(read(4), [0, 0, 0, 0]);
  ring.write(6, [30, 40, 50]); // over frames 6 and 7, then one more
  assert.deepEqual(read(8), [1, 2, 30, 40, 50, 0, 0, 0]);
  assert.equal(ring.played, 12);
});

test("the output ring plays on when dry and drops late frames", () => {
  const ring = new OutputRing(64, 1);
  const out = [new Float32Array(16)];
  ring.write(0, [1]);
  ring.read(out);
  ring.read(out);
  assert.equal(ring.underruns, 2);
  assert.equal(ring.played, 32);
  ring.write(30, [7, 8, 9]); // frames 30 and 31 are past
  ring.read(out);
  assert.equal(out[0][0], 9);
  assert.ok(!out[0].includes(7) && !out[0].includes(8));
  for (let i = 0; i < 3; i++) {
    ring.read(out);
    assert.ok(!out[0].includes(7), "a late frame came round the ring");
  }
});

test("audio latency method sums queue and context latencies", () => {
  assert.equal(
    audioLatencySeconds({ queuedFrames: 4800, sampleRate: 48000, baseLatency: 0.005, outputLatency: 0.01 }),
    0.115,
  );
  assert.equal(audioLatencySeconds({ queuedFrames: 0, sampleRate: 0 }), null);
});

test("mumble offer is off until a listener registers", () => {
  const offer = createMumbleOffer();
  assert.equal(offer.suppressesVoipCapture(), false);
  offer.offer({ position: [1, 2, 3] });
  assert.deepEqual(offer.latest(), { position: [1, 2, 3] });
  let seen = null;
  offer.onValues((v) => { seen = v; });
  assert.equal(offer.suppressesVoipCapture(), true);
  offer.offer({ position: [4, 5, 6] });
  assert.deepEqual(seen, { position: [4, 5, 6] });
});

// E4.4 browser host legs against fake targets. The fakes
// record listeners so detach can prove removal, and every
// platform surface (window, document, navigator, canvas,
// clock) is injected through attachBrowserHost options.

import {
  MAX_DROP_BYTES,
  attachBrowserHost,
  canvasSizeFor,
  cursorCssFor,
  dropAccepted,
  engineKeyForEvent,
  engineMouseButton,
  gamepadSnapshot,
  glCapabilitiesFromContext,
  wheelSteps,
} from "./host.js";

class FakeTarget {
  constructor() {
    this.listeners = new Map();
  }
  addEventListener(type, handler) {
    if (!this.listeners.has(type)) this.listeners.set(type, new Set());
    this.listeners.get(type).add(handler);
  }
  removeEventListener(type, handler) {
    this.listeners.get(type)?.delete(handler);
  }
  listenerCount() {
    let count = 0;
    for (const handlers of this.listeners.values()) count += handlers.size;
    return count;
  }
  dispatch(type, props = {}) {
    const event = {
      type,
      defaultPrevented: false,
      preventDefault() {
        this.defaultPrevented = true;
      },
      ...props,
    };
    for (const handler of [...(this.listeners.get(type) ?? [])]) {
      handler(event);
    }
    return event;
  }
}

class FakeElement extends FakeTarget {
  constructor(tag) {
    super();
    this.tag = tag;
    this.style = {};
    this.value = "";
    this.focused = false;
    this.removed = false;
    this.attributes = {};
  }
  setAttribute(name, value) {
    this.attributes[name] = value;
  }
  focus() {
    this.focused = true;
  }
  blur() {
    this.focused = false;
  }
  remove() {
    this.removed = true;
  }
}

function fakeGl(overrides = {}) {
  const params = new Map([
    [0x1f02, "WebGL 2.0 (OpenGL ES 3.0 Chromium)"],
    [0x0d33, 16384],
    [0x8b4d, 32],
    [0x8872, 16],
  ]);
  return {
    VERSION: 0x1f02,
    MAX_TEXTURE_SIZE: 0x0d33,
    MAX_COMBINED_TEXTURE_IMAGE_UNITS: 0x8b4d,
    MAX_TEXTURE_IMAGE_UNITS: 0x8872,
    getParameter(name) {
      return params.get(name) ?? null;
    },
    getSupportedExtensions() {
      return [
        "EXT_texture_filter_anisotropic",
        "EXT_color_buffer_float",
        "OES_texture_float_linear",
      ];
    },
    ...overrides,
  };
}

class FakeCanvas extends FakeTarget {
  constructor() {
    super();
    this.clientWidth = 800;
    this.clientHeight = 600;
    this.width = 300;
    this.height = 150;
    this.style = {};
    this.gl = fakeGl();
    this.glRequests = [];
    this.focused = false;
  }
  focus() {
    this.focused = true;
  }
  getContext(kind, attributes) {
    this.glRequests.push([kind, attributes]);
    return this.gl;
  }
  requestPointerLock() {
    return Promise.resolve();
  }
  requestFullscreen() {
    return Promise.resolve();
  }
}

class FakeDocument extends FakeTarget {
  constructor() {
    super();
    this.title = "";
    this.hidden = false;
    this.visibilityState = "visible";
    this.fullscreenEnabled = true;
    this.pointerLockElement = null;
    this.fullscreenElement = null;
    this.created = [];
    this.body = {
      children: [],
      appendChild(child) {
        this.children.push(child);
      },
      removeChild(child) {
        this.children = this.children.filter((c) => c !== child);
      },
    };
  }
  createElement(tag) {
    const element = new FakeElement(tag);
    this.created.push(element);
    return element;
  }
  exitPointerLock() {
    this.pointerLockElement = null;
  }
  exitFullscreen() {
    this.fullscreenElement = null;
    return Promise.resolve();
  }
}

function makeHost(overrides = {}) {
  const canvas = overrides.canvas ?? new FakeCanvas();
  const doc = overrides.document ?? new FakeDocument();
  const win = new FakeTarget();
  win.devicePixelRatio = overrides.devicePixelRatio ?? 2;
  win.document = doc;
  const clock = { t: 1000 };
  const nav = overrides.navigator ?? {
    platform: "Linux x86_64",
    getGamepads: () => [],
    clipboard: {
      readText: async () => "clip text",
      writeText: async () => {},
    },
    mediaDevices: { getUserMedia: async () => ({}) },
    storage: { persist: async () => true, getDirectory: async () => { throw new Error("no opfs in fake"); } },
  };
  const host = attachBrowserHost(canvas, {
    window: win,
    document: doc,
    navigator: nav,
    now: () => clock.t,
    ResizeObserver: null,
    ...(overrides.options ?? {}),
  });
  return { host, canvas, doc, win, nav, clock };
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

function fakePad(overrides = {}) {
  const buttons = Array.from({ length: 17 }, () => ({
    pressed: false,
    value: 0,
  }));
  return {
    index: 0,
    connected: true,
    mapping: "standard",
    buttons,
    axes: [0, 0, 0, 0],
    ...overrides,
  };
}

test("engine key mapping follows keycodes.h", () => {
  const key = (code, k) => engineKeyForEvent({ code, key: k });
  assert.equal(key("KeyA", "a"), 97);
  assert.equal(key("KeyZ", "Z"), 122);
  assert.equal(key("Digit0", ")"), 48);
  assert.equal(key("Digit9", "9"), 57);
  assert.equal(key("Tab", "Tab"), 9);
  assert.equal(key("Enter", "Enter"), 13);
  assert.equal(key("Escape", "Escape"), 27);
  assert.equal(key("Space", " "), 32);
  assert.equal(key("Backspace", "Backspace"), 127);
  assert.equal(key("ArrowUp", "ArrowUp"), 132);
  assert.equal(key("ArrowDown", "ArrowDown"), 133);
  assert.equal(key("ArrowLeft", "ArrowLeft"), 134);
  assert.equal(key("ArrowRight", "ArrowRight"), 135);
  assert.equal(key("AltLeft", "Alt"), 136);
  assert.equal(key("ControlRight", "Control"), 137);
  assert.equal(key("ShiftLeft", "Shift"), 138);
  assert.equal(key("Insert", "Insert"), 139);
  assert.equal(key("Delete", "Delete"), 140);
  assert.equal(key("PageDown", "PageDown"), 141);
  assert.equal(key("PageUp", "PageUp"), 142);
  assert.equal(key("Home", "Home"), 143);
  assert.equal(key("End", "End"), 144);
  assert.equal(key("F1", "F1"), 145);
  assert.equal(key("F12", "F12"), 156);
  assert.equal(key("F15", "F15"), 159);
  assert.equal(key("NumpadEnter", "Enter"), 169);
  assert.equal(key("Numpad0", "0"), 170);
  assert.equal(key("Backquote", "`"), 371);
  assert.equal(key("Backquote", "~"), 371);
  assert.equal(key("Minus", "_"), 45);
  assert.equal(key("Slash", "?"), 47);
  // Meta splits like SDL: K_SUPER off Apple, K_COMMAND on it.
  assert.equal(engineKeyForEvent({ code: "MetaLeft", key: "Meta" }), 329);
  assert.equal(
    engineKeyForEvent({ code: "MetaLeft", key: "Meta" }, { apple: true }),
    128,
  );
  // No code: the character itself, lowercased.
  assert.equal(engineKeyForEvent({ key: "Q" }), 113);
  assert.equal(engineKeyForEvent({ key: "ArrowUp" }), 132);
  assert.equal(engineKeyForEvent({ key: "Unidentified" }), null);
  assert.equal(engineKeyForEvent({ code: "BrowserBack", key: "BrowserBack" }), null);
  assert.equal(engineKeyForEvent({}), null);
});

test("pure helpers: mouse, wheel, size, cursor, drop limit", () => {
  assert.equal(engineMouseButton(0), 0); // left, K_MOUSE1
  assert.equal(engineMouseButton(2), 1); // right, K_MOUSE2
  assert.equal(engineMouseButton(1), 2); // middle, K_MOUSE3
  assert.equal(engineMouseButton(3), 3);
  assert.equal(engineMouseButton(4), 4);
  assert.equal(engineMouseButton(5), null);
  assert.deepEqual(wheelSteps(100, 0), { steps: 1, remainder: 0 });
  assert.deepEqual(wheelSteps(40, 0, 40), { steps: 0, remainder: 80 });
  assert.deepEqual(wheelSteps(40, 0, 80), { steps: 1, remainder: 20 });
  assert.deepEqual(wheelSteps(-3, 1), { steps: -1, remainder: 0 });
  assert.deepEqual(wheelSteps(1, 2), { steps: 1, remainder: 0 });
  assert.deepEqual(canvasSizeFor(800, 600, 2), {
    width: 1600,
    height: 1200,
    scaleMilli: 2000,
  });
  assert.deepEqual(canvasSizeFor(801, 601, 1.5), {
    width: 1202,
    height: 902,
    scaleMilli: 1500,
  });
  assert.deepEqual(canvasSizeFor(800, 600, 0), {
    width: 800,
    height: 600,
    scaleMilli: 1000,
  });
  assert.equal(cursorCssFor("None"), "none");
  assert.equal(cursorCssFor("Crosshair"), "crosshair");
  assert.equal(cursorCssFor("Bogus"), "default");
  assert.equal(MAX_DROP_BYTES, 64 * 1024 * 1024);
  assert.equal(dropAccepted(MAX_DROP_BYTES), true);
  assert.equal(dropAccepted(MAX_DROP_BYTES + 1), false);
});

test("keyboard queues Key and Text, console key queues no text", () => {
  const { host, win } = makeHost();
  host.drainFrame(1000);
  win.dispatch("keydown", { code: "KeyA", key: "A", timeStamp: 1016 });
  win.dispatch("keydown", {
    code: "KeyA",
    key: "a",
    repeat: true,
    timeStamp: 1048,
  });
  win.dispatch("keyup", { code: "KeyA", key: "a", timeStamp: 1064 });
  const tab = win.dispatch("keydown", {
    code: "Tab",
    key: "Tab",
    timeStamp: 1080,
  });
  win.dispatch("keydown", { code: "Backquote", key: "`", timeStamp: 1096 });
  win.dispatch("keydown", {
    code: "KeyR",
    key: "r",
    ctrlKey: true,
    timeStamp: 1112,
  });
  win.dispatch("keydown", {
    code: "KeyA",
    key: "a",
    ctrlKey: true,
    timeStamp: 1128,
  });
  win.dispatch("keydown", {
    code: "Backspace",
    key: "Backspace",
    timeStamp: 1144,
  });
  // Keys typed into an embedder form field are ignored.
  win.dispatch("keydown", {
    code: "KeyB",
    key: "b",
    target: { tagName: "INPUT" },
    timeStamp: 1150,
  });
  const frame = host.drainFrame(1160);
  assert.deepEqual(frame.events, [
    { type: "Key", key: 97, down: true, repeat: false, timeMs: 1016 },
    { type: "Text", text: "A", timeMs: 1016 },
    { type: "Key", key: 97, down: true, repeat: true, timeMs: 1048 },
    { type: "Text", text: "a", timeMs: 1048 },
    { type: "Key", key: 97, down: false, repeat: false, timeMs: 1064 },
    { type: "Key", key: 9, down: true, repeat: false, timeMs: 1080 },
    { type: "Key", key: 371, down: true, repeat: false, timeMs: 1096 },
    { type: "Key", key: 114, down: true, repeat: false, timeMs: 1112 },
    { type: "Text", text: "\x12", timeMs: 1112 },
    { type: "Key", key: 97, down: true, repeat: false, timeMs: 1128 },
    { type: "Text", text: "\x01", timeMs: 1128 },
    { type: "Key", key: 127, down: true, repeat: false, timeMs: 1144 },
    { type: "Text", text: "\b", timeMs: 1144 },
  ]);
  assert.equal(tab.defaultPrevented, true);
  host.detach();
});

test("mouse motion, buttons, and wheel steps with SDL sign", () => {
  const { host, canvas, win } = makeHost();
  host.drainFrame(1000);
  win.dispatch("mousemove", { target: canvas, clientX: 10, clientY: 10, timeStamp: 1016 });
  win.dispatch("mousemove", { target: canvas, clientX: 14, clientY: 7, timeStamp: 1032 });
  win.dispatch("mousemove", {
    target: canvas,
    movementX: 5,
    movementY: -2,
    clientX: 0,
    clientY: 0,
    timeStamp: 1048,
  });
  canvas.dispatch("mousedown", { button: 2, timeStamp: 1064 });
  canvas.dispatch("mousedown", { button: 1, timeStamp: 1080 });
  win.dispatch("mouseup", { button: 2, timeStamp: 1096 });
  win.dispatch("mouseup", { button: 0, timeStamp: 1112 }); // never held
  const menu = canvas.dispatch("contextmenu", {});
  // Two 60px notches down: one step total, dy negative
  // because contract dy positive is wheel up.
  canvas.dispatch("wheel", { deltaX: 0, deltaY: 60, deltaMode: 0, timeStamp: 1128 });
  canvas.dispatch("wheel", { deltaX: 0, deltaY: 60, deltaMode: 0, timeStamp: 1144 });
  // 120px back up against the 20px remainder nets one step up.
  canvas.dispatch("wheel", { deltaX: 0, deltaY: -120, deltaMode: 0, timeStamp: 1160 });
  win.dispatch("mouseup", { button: 1, timeStamp: 1168 });
  // Motion over other page elements is not game input.
  win.dispatch("mousemove", {
    target: { tagName: "DIV" },
    movementX: 9,
    movementY: 9,
    timeStamp: 1170,
  });
  const frame = host.drainFrame(1176);
  assert.deepEqual(frame.events, [
    { type: "MouseMotion", dx: 4, dy: -3, timeMs: 1032 },
    { type: "MouseMotion", dx: 5, dy: -2, timeMs: 1048 },
    { type: "MouseButton", button: 1, down: true, timeMs: 1064 },
    { type: "MouseButton", button: 2, down: true, timeMs: 1080 },
    { type: "MouseButton", button: 1, down: false, timeMs: 1096 },
    { type: "Wheel", dx: 0, dy: -1, timeMs: 1144 },
    { type: "Wheel", dx: 0, dy: 1, timeMs: 1160 },
    { type: "MouseButton", button: 2, down: false, timeMs: 1168 },
  ]);
  assert.equal(menu.defaultPrevented, true);
  assert.equal(canvas.focused, true);
  host.detach();
});

test("resize queues device pixels and tracks DPR changes", () => {
  const { host, canvas, win } = makeHost();
  const first = host.drainFrame(1000);
  assert.deepEqual(first.events, [
    { type: "Resize", size: { width: 1600, height: 1200, scaleMilli: 2000 } },
  ]);
  assert.equal(canvas.width, 1600);
  assert.equal(canvas.height, 1200);
  assert.deepEqual(host.size(), {
    width: 1600,
    height: 1200,
    scaleMilli: 2000,
  });
  // No change, no event.
  assert.deepEqual(host.drainFrame(1016).events, []);
  canvas.clientWidth = 1024;
  win.dispatch("resize", {});
  assert.deepEqual(host.drainFrame(1032).events, [
    { type: "Resize", size: { width: 2048, height: 1200, scaleMilli: 2000 } },
  ]);
  // DPR change alone, caught by the drain poll.
  win.devicePixelRatio = 1;
  assert.deepEqual(host.drainFrame(1048).events, [
    { type: "Resize", size: { width: 1024, height: 600, scaleMilli: 1000 } },
  ]);
  assert.equal(canvas.width, 1024);
  host.detach();
});

test("blur releases held input; hidden time reports once", () => {
  const { host, canvas, doc, win, clock } = makeHost();
  host.drainFrame(1000);
  win.dispatch("keydown", { code: "KeyW", key: "w", timeStamp: 1016 });
  canvas.dispatch("mousedown", { button: 0, timeStamp: 1032 });
  win.dispatch("blur", { timeStamp: 1048 });
  win.dispatch("focus", {});
  clock.t = 2000;
  doc.hidden = true;
  doc.dispatch("visibilitychange", {});
  clock.t = 7000;
  doc.hidden = false;
  doc.dispatch("visibilitychange", {});
  const frame = host.drainFrame(7016);
  assert.deepEqual(frame.events, [
    { type: "Key", key: 119, down: true, repeat: false, timeMs: 1016 },
    { type: "Text", text: "w", timeMs: 1016 },
    { type: "MouseButton", button: 0, down: true, timeMs: 1032 },
    { type: "Key", key: 119, down: false, repeat: false, timeMs: 1048 },
    { type: "MouseButton", button: 0, down: false, timeMs: 1048 },
    { type: "Focus", focused: false },
    { type: "Focus", focused: true },
    { type: "Visibility", visible: false },
    { type: "Visibility", visible: true },
  ]);
  assert.equal(frame.hiddenMs, 5000);
  assert.equal(host.drainFrame(7032).hiddenMs, 0);
  host.detach();
});

test("pointer lock outcomes: granted, revoked, requested exit", async () => {
  const { host, canvas, doc } = makeHost();
  host.drainFrame(1000);
  assert.equal(await host.execute({ type: "SetPointerLock", locked: true }), true);
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  // User Esc: the element clears with no exit request.
  doc.pointerLockElement = null;
  doc.dispatch("pointerlockchange", {});
  assert.deepEqual(host.drainFrame(1016).events, [
    { type: "PointerLockChanged", locked: true, outcome: "Granted" },
    { type: "PointerLockChanged", locked: false, outcome: "RevokedByUser" },
    // The browser kept the Escape that did it.
    { type: "Key", key: 27, down: true, repeat: false, timeMs: 1000 },
    { type: "Key", key: 27, down: false, repeat: false, timeMs: 1000 },
  ]);
  // Requested exit reports Granted.
  await host.execute({ type: "SetPointerLock", locked: true });
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  host.drainFrame(1032);
  assert.equal(await host.execute({ type: "SetPointerLock", locked: false }), true);
  doc.dispatch("pointerlockchange", {});
  assert.deepEqual(host.drainFrame(1048).events, [
    { type: "PointerLockChanged", locked: false, outcome: "Granted" },
  ]);
  // Unlock when not locked is a quiet no-op.
  assert.equal(await host.execute({ type: "SetPointerLock", locked: false }), true);
  assert.deepEqual(host.drainFrame(1064).events, []);
  host.detach();
});

test("a wanted but unheld pointer lock shows the cursor and drops motion", async () => {
  const { host, canvas, doc, win } = makeHost();
  host.drainFrame(1000);
  const move = () => win.dispatch("mousemove", { movementX: 5, movementY: 0, clientX: 10, clientY: 10 });
  const moved = () => host.drainFrame(1016).events.some((e) => e.type === "MouseMotion");
  await host.execute({ type: "SetCursor", cursor: "None" });
  // A menu: no lock wanted, the engine draws the cursor.
  move();
  assert.equal(moved(), true);
  assert.equal(canvas.style.cursor, "none");
  // In a match without the lock.
  await host.execute({ type: "SetPointerLock", locked: true });
  move();
  assert.equal(moved(), false);
  assert.equal(canvas.style.cursor, "default");
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  host.drainFrame(1016);
  move();
  assert.equal(moved(), true);
  assert.equal(canvas.style.cursor, "none");
  // The browser's Escape.
  doc.pointerLockElement = null;
  doc.dispatch("pointerlockchange", {});
  host.drainFrame(1016);
  move();
  assert.equal(moved(), false);
  assert.equal(canvas.style.cursor, "default");
  host.detach();
});

test("pointer lock wanted outside a gesture is claimed on the next press", async () => {
  const canvas = new FakeCanvas();
  let requests = 0;
  canvas.requestPointerLock = () => { requests++; return Promise.resolve(); };
  const activation = { isActive: false };
  const { host, doc } = makeHost({
    canvas,
    navigator: { platform: "Linux x86_64", getGamepads: () => [], userActivation: activation },
  });
  host.drainFrame(1000);
  // Engine grabs from a frame, not a gesture: held, not refused.
  assert.equal(await host.execute({ type: "SetPointerLock", locked: true }), true);
  assert.equal(requests, 0);
  assert.deepEqual(host.drainFrame(1016).events, []);
  // The next press on the canvas claims it.
  canvas.dispatch("mousedown", { button: 0, timeStamp: 1020 });
  assert.equal(requests, 1);
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  // A press while locked requests nothing more.
  canvas.dispatch("mousedown", { button: 0, timeStamp: 1030 });
  assert.equal(requests, 1);
  // User Esc, then a press: the want still holds, claim again.
  doc.pointerLockElement = null;
  doc.dispatch("pointerlockchange", {});
  canvas.dispatch("mousedown", { button: 0, timeStamp: 1040 });
  assert.equal(requests, 2);
  // Once the engine releases the grab a press claims nothing.
  await host.execute({ type: "SetPointerLock", locked: false });
  canvas.dispatch("mousedown", { button: 0, timeStamp: 1050 });
  assert.equal(requests, 2);
  host.detach();
});

test("pointer lock denied once and unsupported", async () => {
  const canvas = new FakeCanvas();
  canvas.requestPointerLock = () => Promise.reject(new Error("no gesture"));
  const denied = makeHost({ canvas });
  denied.host.drainFrame(1000);
  assert.equal(
    await denied.host.execute({ type: "SetPointerLock", locked: true }),
    false,
  );
  // The error event for the same refusal must not double up.
  denied.doc.dispatch("pointerlockerror", {});
  assert.deepEqual(denied.host.drainFrame(1016).events, [
    { type: "PointerLockChanged", locked: false, outcome: "Denied" },
  ]);
  denied.host.detach();

  const bare = new FakeCanvas();
  bare.requestPointerLock = undefined;
  const unsupported = makeHost({ canvas: bare });
  unsupported.host.drainFrame(1000);
  assert.equal(
    await unsupported.host.execute({ type: "SetPointerLock", locked: true }),
    false,
  );
  assert.deepEqual(unsupported.host.drainFrame(1016).events, [
    { type: "PointerLockChanged", locked: false, outcome: "Unsupported" },
  ]);
  assert.equal(unsupported.host.capabilities().pointerLock, false);
  unsupported.host.detach();
});

test("fullscreen outcomes: granted, revoked, denied, unsupported", async () => {
  const { host, canvas, doc } = makeHost();
  host.drainFrame(1000);
  assert.equal(await host.execute({ type: "SetFullscreen", fullscreen: true }), true);
  doc.fullscreenElement = canvas;
  doc.dispatch("fullscreenchange", {});
  doc.fullscreenElement = null;
  doc.dispatch("fullscreenchange", {});
  assert.deepEqual(host.drainFrame(1016).events, [
    { type: "FullscreenChanged", fullscreen: true, outcome: "Granted" },
    { type: "FullscreenChanged", fullscreen: false, outcome: "RevokedByUser" },
  ]);
  canvas.requestFullscreen = () => Promise.reject(new Error("denied"));
  assert.equal(await host.execute({ type: "SetFullscreen", fullscreen: true }), false);
  assert.deepEqual(host.drainFrame(1032).events, [
    { type: "FullscreenChanged", fullscreen: false, outcome: "Denied" },
  ]);
  host.detach();

  const bare = new FakeCanvas();
  bare.requestFullscreen = undefined;
  const unsupported = makeHost({ canvas: bare });
  unsupported.host.drainFrame(1000);
  assert.equal(
    await unsupported.host.execute({ type: "SetFullscreen", fullscreen: true }),
    false,
  );
  assert.deepEqual(unsupported.host.drainFrame(1016).events, [
    { type: "FullscreenChanged", fullscreen: false, outcome: "Unsupported" },
  ]);
  unsupported.host.detach();
});

test("gamepad snapshots: standard state, non-standard counts", () => {
  const pad = fakePad();
  pad.buttons[0].pressed = true;
  pad.buttons[9].pressed = true;
  pad.buttons[6].value = 0.5;
  pad.buttons[7].value = 1;
  pad.axes = [1, -1, 0.5, 0];
  assert.deepEqual(gamepadSnapshot(pad), {
    id: 0,
    connected: true,
    mapping: "Standard",
    buttonCount: 17,
    axisCount: 4,
    buttons: (1 << 0) | (1 << 9),
    axes: [32767, -32768, 16384, 0],
    triggers: [32768, 65535],
  });
  const odd = fakePad({
    index: 2,
    mapping: "",
    buttons: Array.from({ length: 12 }, () => ({ pressed: true, value: 1 })),
    axes: [1, 1, 1, 1, 1, 1],
  });
  assert.deepEqual(gamepadSnapshot(odd), {
    id: 2,
    connected: true,
    mapping: "NonStandard",
    buttonCount: 12,
    axisCount: 6,
    buttons: 0,
    axes: [0, 0, 0, 0],
    triggers: [0, 0],
  });
});

test("gamepad connect, drain snapshots, revealed, rumble", async () => {
  const pad = fakePad({ index: 1 });
  pad.buttons[1].pressed = true;
  const rumbleCalls = [];
  pad.vibrationActuator = {
    playEffect: async (kind, params) => {
      rumbleCalls.push([kind, params]);
    },
  };
  const nav = {
    platform: "Linux",
    getGamepads: () => [null, pad],
    clipboard: {},
  };
  const { host, win } = makeHost({ navigator: nav });
  const before = host.drainFrame(1000);
  // A polled pad reveals presence even before any event.
  assert.equal(before.gamepadsRevealed, true);
  assert.equal(before.controllers.length, 1);
  assert.equal(before.controllers[0].id, 1);
  assert.equal(before.controllers[0].buttons, 1 << 1);
  win.dispatch("gamepadconnected", { gamepad: pad });
  win.dispatch("gamepaddisconnected", { gamepad: pad });
  assert.deepEqual(host.drainFrame(1016).events, [
    { type: "ControllerConnected", id: 1 },
    { type: "ControllerDisconnected", id: 1 },
  ]);
  assert.equal(
    await host.execute({
      type: "Rumble",
      controller: 1,
      strong: 65535,
      weak: 0,
      durationMs: 120,
    }),
    true,
  );
  assert.deepEqual(rumbleCalls, [
    [
      "dual-rumble",
      { duration: 120, startDelay: 0, strongMagnitude: 1, weakMagnitude: 0 },
    ],
  ]);
  assert.equal(
    await host.execute({
      type: "Rumble",
      controller: 9,
      strong: 1,
      weak: 1,
      durationMs: 10,
    }),
    false,
  );
  host.detach();

  const hidden = makeHost();
  const frame = hidden.host.drainFrame(1000);
  assert.equal(frame.gamepadsRevealed, false);
  assert.deepEqual(frame.controllers, []);
  hidden.host.detach();
});

test("drop files whole under the limit, rejects over it unread", async () => {
  const { host, canvas } = makeHost();
  host.drainFrame(1000);
  let bigRead = false;
  const small = {
    name: "pak0.pk3",
    size: 3,
    arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer,
  };
  const big = {
    name: "huge.pk3",
    size: MAX_DROP_BYTES + 1,
    arrayBuffer: async () => {
      bigRead = true;
      return new ArrayBuffer(0);
    },
  };
  const broken = {
    name: "broken.pk3",
    size: 10,
    arrayBuffer: async () => {
      throw new Error("gone");
    },
  };
  const over = canvas.dispatch("dragover", {});
  canvas.dispatch("drop", { dataTransfer: { files: [small, big, broken] } });
  await tick();
  assert.equal(over.defaultPrevented, true);
  assert.equal(bigRead, false);
  const events = host.drainFrame(1016).events;
  assert.equal(events.length, 3);
  assert.equal(events[0].type, "DropFile");
  assert.equal(events[0].name, "pak0.pk3");
  assert.deepEqual([...events[0].bytes], [1, 2, 3]);
  assert.deepEqual(events[1], {
    type: "DropRejected",
    name: "huge.pk3",
    sizeBytes: MAX_DROP_BYTES + 1,
    reason: "TooLarge",
  });
  assert.deepEqual(events[2], {
    type: "DropRejected",
    name: "broken.pk3",
    sizeBytes: 10,
    reason: "Unreadable",
  });
  // Directory drops reject by entry, not by file.
  canvas.dispatch("drop", {
    dataTransfer: {
      items: [
        {
          kind: "file",
          webkitGetAsEntry: () => ({ isDirectory: true, name: "baseoa" }),
          getAsFile: () => null,
        },
      ],
      files: [],
    },
  });
  await tick();
  assert.deepEqual(host.drainFrame(1032).events, [
    {
      type: "DropRejected",
      name: "baseoa",
      sizeBytes: 0,
      reason: "Directory",
    },
  ]);
  host.detach();
});

test("clipboard write, read outcomes, and paste gesture", async () => {
  const written = [];
  const nav = {
    platform: "Linux",
    getGamepads: () => [],
    clipboard: {
      readText: async () => "hello",
      writeText: async (text) => {
        written.push(text);
      },
    },
  };
  const { host, win } = makeHost({ navigator: nav });
  host.drainFrame(1000);
  assert.equal(await host.execute({ type: "WriteClipboard", text: "gg" }), true);
  assert.deepEqual(written, ["gg"]);
  assert.equal(await host.execute({ type: "ReadClipboard", id: 7 }), true);
  win.dispatch("paste", {
    clipboardData: { getData: () => "pasted text" },
  });
  assert.deepEqual(host.drainFrame(1016).events, [
    {
      type: "ClipboardRead",
      id: 7,
      result: { ok: true, text: "hello" },
    },
    { type: "Paste", text: "pasted text" },
  ]);
  host.detach();

  for (const [clipboard, error] of [
    [{ readText: async () => "" }, "Empty"],
    [
      {
        readText: async () => {
          throw new Error("denied");
        },
      },
      "Denied",
    ],
    [{}, "Unsupported"],
  ]) {
    const attempt = makeHost({
      navigator: { platform: "Linux", getGamepads: () => [], clipboard },
    });
    attempt.host.drainFrame(1000);
    await attempt.host.execute({ type: "ReadClipboard", id: 1 });
    assert.deepEqual(attempt.host.drainFrame(1016).events, [
      { type: "ClipboardRead", id: 1, result: { ok: false, error } },
    ]);
    attempt.host.detach();
  }
});

test("cursor, title, and IME text input with composition", async () => {
  const { host, canvas, doc } = makeHost();
  host.drainFrame(1000);
  assert.equal(await host.execute({ type: "SetCursor", cursor: "None" }), true);
  assert.equal(canvas.style.cursor, "none");
  assert.equal(
    await host.execute({ type: "SetWindowTitle", title: "OpenArena" }),
    true,
  );
  assert.equal(doc.title, "OpenArena");
  // Rect is device pixels; the element places in CSS pixels
  // at DPR 2.
  assert.equal(
    await host.execute({
      type: "SetTextInput",
      enabled: true,
      rect: { x: 200, y: 100, width: 400, height: 40 },
    }),
    true,
  );
  const element = doc.created[0];
  assert.equal(element.focused, true);
  assert.equal(element.style.left, "100px");
  assert.equal(element.style.top, "50px");
  assert.equal(element.style.width, "200px");
  element.dispatch("compositionstart", {});
  element.dispatch("compositionupdate", { data: "ka" });
  element.dispatch("compositionend", { data: "ka", timeStamp: 1016 });
  // Virtual keyboard input with no keydown behind it queues.
  element.dispatch("input", { data: "x", timeStamp: 1032 });
  assert.deepEqual(host.drainFrame(1048).events, [
    { type: "TextComposition", text: "ka", cursor: 2 },
    { type: "Text", text: "ka", timeMs: 1016 },
    { type: "TextComposition", text: "", cursor: 0 },
    { type: "Text", text: "x", timeMs: 1032 },
  ]);
  assert.equal(
    await host.execute({ type: "SetTextInput", enabled: false, rect: null }),
    true,
  );
  assert.equal(element.focused, false);
  host.detach();
  assert.equal(element.removed, true);
});

test("GL context creation, capabilities, loss, and restore", async () => {
  const { host, canvas } = makeHost();
  host.drainFrame(1000);
  assert.deepEqual(glCapabilitiesFromContext(fakeGl()), {
    versionMajor: 2,
    versionMinor: 0,
    maxTextureSize: 16384,
    maxTextureUnits: 32,
    anisotropicFiltering: true,
    floatColorBuffer: true,
    depthTexture: true,
    extensions: [
      "EXT_texture_filter_anisotropic",
      "EXT_color_buffer_float",
      "OES_texture_float_linear",
    ],
  });
  assert.equal(
    await host.execute({
      type: "CreateGlContext",
      attributes: {
        alpha: false,
        depthBits: 24,
        stencilBits: 8,
        antialias: true,
        preserveDrawingBuffer: false,
        powerPreference: "HighPerformance",
      },
    }),
    true,
  );
  assert.deepEqual(canvas.glRequests, [
    [
      "webgl2",
      {
        alpha: false,
        depth: true,
        stencil: true,
        antialias: true,
        preserveDrawingBuffer: false,
        powerPreference: "high-performance",
        failIfMajorPerformanceCaveat: false,
      },
    ],
  ]);
  assert.equal(host.gl(), canvas.gl);
  const created = host.drainFrame(1016).events;
  assert.equal(created.length, 1);
  assert.equal(created[0].type, "GlContextCreated");
  assert.equal(created[0].capabilities.versionMajor, 2);
  assert.deepEqual(created[0].canvas, {
    width: 1600,
    height: 1200,
    scaleMilli: 2000,
  });
  const lost = canvas.dispatch("webglcontextlost", {});
  assert.equal(lost.defaultPrevented, true);
  assert.deepEqual(host.drainFrame(1032).events, [{ type: "GlContextLost" }]);
  canvas.dispatch("webglcontextrestored", {});
  const restored = host.drainFrame(1048).events;
  assert.equal(restored.length, 1);
  assert.equal(restored[0].type, "GlContextCreated");
  host.detach();

  const bare = new FakeCanvas();
  bare.gl = null;
  const failed = makeHost({ canvas: bare });
  failed.host.drainFrame(1000);
  assert.equal(
    await failed.host.execute({
      type: "CreateGlContext",
      attributes: { depthBits: 24, stencilBits: 0 },
    }),
    false,
  );
  assert.deepEqual(failed.host.drainFrame(1016).events, [
    { type: "GlContextLost" },
  ]);
  failed.host.detach();
});

test("queue overflow drops oldest and synthesizes releases", () => {
  const { host } = makeHost({ options: { capacity: 3 } });
  host.drainFrame(1000);
  host.queue({ type: "Key", key: 97, down: false, repeat: false, timeMs: 1 });
  host.queue({ type: "Text", text: "a", timeMs: 2 });
  host.queue({ type: "Text", text: "b", timeMs: 3 });
  host.queue({ type: "Text", text: "c", timeMs: 4 });
  assert.equal(host.dropped(), 1);
  assert.equal(host.pending(), 3);
  assert.deepEqual(host.drainFrame(1016).events, [
    { type: "Key", key: 97, down: false, repeat: false, timeMs: 1016 },
    { type: "Text", text: "a", timeMs: 2 },
    { type: "Text", text: "b", timeMs: 3 },
    { type: "Text", text: "c", timeMs: 4 },
  ]);
  host.detach();
});

test("Present finishes the frame on a worker's OffscreenCanvas only", async () => {
  // A worker context queues GL commands to another thread; a
  // frame heavier than the pace it is issued at grows the queue
  // until the canvas never shows. finish() bounds it to one frame.
  const finishesOver = async (makeCanvas) => {
    const canvas = makeCanvas();
    const finishes = [];
    canvas.gl.finish = () => finishes.push("finish");
    const { host } = makeHost({ canvas });
    await host.execute({ type: "Present" });
    const beforeContext = finishes.length;
    await host.execute({ type: "CreateGlContext", attributes: {} });
    await host.execute({ type: "Present" });
    await host.execute({ type: "Present" });
    host.detach();
    return { beforeContext, total: finishes.length };
  };
  const saved = globalThis.OffscreenCanvas;
  class FakeOffscreen extends FakeCanvas {}
  globalThis.OffscreenCanvas = FakeOffscreen;
  try {
    assert.deepEqual(await finishesOver(() => new FakeOffscreen()),
      { beforeContext: 0, total: 2 }, "one finish per Present once a context exists");
    assert.deepEqual(await finishesOver(() => new FakeCanvas()),
      { beforeContext: 0, total: 0 }, "a page canvas is not finished");
  } finally {
    if (saved === undefined) delete globalThis.OffscreenCanvas;
    else globalThis.OffscreenCanvas = saved;
  }
});

test("capabilities, presentation requests, unknown types", async () => {
  const seen = [];
  const { host } = makeHost({
    options: {
      onLog: (text) => seen.push(["log", text]),
      onPresent: () => seen.push(["present"]),
      onFatal: (fault) => seen.push(["fatal", fault.code]),
      onExit: () => seen.push(["exit"]),
    },
  });
  host.drainFrame(1000);
  const caps = host.capabilities();
  assert.equal(caps.pointerLock, true);
  assert.equal(caps.fullscreen, true);
  assert.equal(caps.gamepad, true);
  assert.equal(caps.glContext, true);
  assert.equal(caps.clipboardRead, true);
  assert.equal(caps.clipboardWrite, true);
  assert.equal(caps.dragDropFiles, true);
  assert.equal(caps.persistentStorage, true);
  assert.equal(caps.textInput, true);
  assert.equal(caps.windowTitle, true);
  assert.equal(caps.cursorShape, true);
  assert.deepEqual(
    await host.executeRequests([
      { type: "Log", text: "hello" },
      { type: "Present" },
      { type: "Fatal", fault: { code: "EngineError", message: "boom" } },
      { type: "Exit" },
      // Storage is accepted; its completion queues for drain.
      // Random settles into the next drain.
      { type: "Storage", request: { id: 1, kind: "Quota", class: "UserState", durability: "BestEffort", path: "baseoa" } },
      { type: "Random", id: 2, len: 16 },
    ]),
    [true, true, true, true, true, true],
  );
  assert.deepEqual(seen, [
    ["log", "hello"],
    ["present"],
    ["fatal", "EngineError"],
    ["exit"],
  ]);
  await assert.rejects(() => host.execute({ type: "Bogus" }), TypeError);
  host.detach();
});

test("detach removes listeners and ignores later arrivals", async () => {
  const { host, canvas, doc, win } = makeHost();
  host.drainFrame(1000);
  assert.ok(win.listenerCount() > 0);
  assert.ok(canvas.listenerCount() > 0);
  assert.ok(doc.listenerCount() > 0);
  // Hold pointer lock so detach has to release it.
  await host.execute({ type: "SetPointerLock", locked: true });
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  host.detach();
  host.detach();
  assert.equal(win.listenerCount(), 0);
  assert.equal(canvas.listenerCount(), 0);
  assert.equal(doc.listenerCount(), 0);
  assert.equal(doc.pointerLockElement, null);
  assert.equal(doc.created[0].removed, true);
  win.dispatch("keydown", { code: "KeyA", key: "a", timeStamp: 1016 });
  assert.equal(host.queue({ type: "Text", text: "x", timeMs: 1 }), false);
  assert.equal(await host.execute({ type: "Present" }), false);
  assert.deepEqual(host.drainFrame(1032).events, []);
});

// E4.2 storage: OPFS and memory backends share one contract
// executor, so the same suite runs against both. The fake
// OPFS implements directory and file handles with rename.
import {
  createDemoDownloadSink,
  createMemoryStorageHost,
  createOpfsStorageHost,
  packCacheKey,
  readSuppliedDemo,
} from "./host.js";

class FakeFileHandle {
  constructor(dir, name) {
    this.kind = "file";
    this.dir = dir;
    this.name = name;
  }
  async getFile() {
    const bytes = this.dir.files.get(this.name);
    if (!bytes) {
      const err = new Error("not found");
      err.name = "NotFoundError";
      throw err;
    }
    return {
      size: bytes.length,
      arrayBuffer: async () => bytes.slice().buffer,
    };
  }
  async createWritable({ keepExistingData = false } = {}) {
    const dir = this.dir;
    const name = this.name;
    let data = keepExistingData
      ? [...(dir.files.get(name) ?? [])]
      : [];
    let at = 0;
    return {
      async seek(position) { at = position; },
      async write(bytes) {
        for (const byte of bytes) data[at++] = byte;
      },
      async close() { dir.files.set(name, new Uint8Array(data)); },
      async abort() {},
    };
  }
  async move(dir, name) {
    if (dir.locks.get(name)?.count > 0) {
      const err = new Error("target is open elsewhere");
      err.name = "NoModificationAllowedError";
      throw err;
    }
    dir.files.set(name, this.dir.files.get(this.name));
    this.dir.files.delete(this.name);
  }
  // Sync access handles as a worker has them: exclusive
  // read-write, or shared read-only where the browser has
  // modes (dir.supportsModes). Writes past the end grow the
  // file; a write beyond dir.capacityBytes throws as quota.
  async createSyncAccessHandle(options) {
    const dir = this.dir;
    const name = this.name;
    const lock = dir.locks.get(name) ?? { mode: null, count: 0 };
    dir.locks.set(name, lock);
    const readOnly = dir.supportsModes && options?.mode === "read-only";
    if (lock.count > 0 && !(readOnly && lock.mode === "read-only")) {
      const err = new Error("locked");
      err.name = "NoModificationAllowedError";
      throw err;
    }
    lock.mode = readOnly ? "read-only" : "readwrite";
    lock.count++;
    let closed = false;
    const file = () => dir.files.get(name);
    return {
      getSize: () => file().length,
      read(dst, { at }) {
        const n = Math.max(0, Math.min(dst.length, file().length - at));
        dst.set(file().subarray(at, at + n));
        return n;
      },
      write(bytes, { at }) {
        if (readOnly) throw new TypeError("read-only handle");
        const end = at + bytes.length;
        const treeBytes = (d) => [...d.files.values()].reduce((n, b) => n + b.length, 0)
          + [...d.dirs.values()].reduce((n, c) => n + treeBytes(c), 0);
        const root = dir.root;
        const grows = Math.max(0, end - file().length);
        if ((dir.capacityBytes !== undefined && end > dir.capacityBytes) ||
            (root.totalCapacityBytes !== undefined && treeBytes(root) + grows > root.totalCapacityBytes)) {
          const err = new Error("quota");
          err.name = "QuotaExceededError";
          throw err;
        }
        const old = file();
        const next = new Uint8Array(Math.max(old.length, end));
        next.set(old);
        next.set(bytes, at);
        dir.files.set(name, next);
        return bytes.length;
      },
      truncate(size) { dir.files.set(name, file().slice(0, size)); },
      flush() {},
      close() {
        if (closed) return;
        closed = true;
        lock.count--;
        lock.mode = lock.count ? lock.mode : null;
      },
    };
  }
}

class FakeDirHandle {
  constructor(root) {
    this.kind = "directory";
    this.root = root ?? this;
    this.dirs = new Map();
    this.files = new Map();
    this.locks = new Map();
  }
  async getDirectoryHandle(name, { create = false } = {}) {
    if (!this.dirs.has(name)) {
      if (!create) {
        const err = new Error("not found");
        err.name = "NotFoundError";
        throw err;
      }
      const dir = new FakeDirHandle(this.root);
      dir.supportsModes = this.supportsModes;
      dir.capacityBytes = this.capacityBytes;
      this.dirs.set(name, dir);
    }
    return this.dirs.get(name);
  }
  async getFileHandle(name, { create = false } = {}) {
    if (!this.files.has(name) && !create) {
      const err = new Error("not found");
      err.name = "NotFoundError";
      throw err;
    }
    if (!this.files.has(name)) this.files.set(name, new Uint8Array());
    return new FakeFileHandle(this, name);
  }
  async removeEntry(name) {
    if (!this.files.delete(name) && !this.dirs.delete(name)) {
      const err = new Error("not found");
      err.name = "NotFoundError";
      throw err;
    }
  }
  async *entries() {
    for (const [name, dir] of this.dirs) yield [name, dir];
    for (const name of this.files.keys()) {
      yield [name, new FakeFileHandle(this, name)];
    }
  }
}

function fakeOpfsNavigator(persisted, { supportsModes = true, capacityBytes, totalCapacityBytes, quota = 1000000 } = {}) {
  const root = new FakeDirHandle();
  root.totalCapacityBytes = totalCapacityBytes;
  root.supportsModes = supportsModes;
  root.capacityBytes = capacityBytes;
  return {
    root,
    navigator: {
      storage: {
        getDirectory: async () => root,
        persist: async () => persisted,
        estimate: async () => ({ usage: 12, quota }),
      },
    },
  };
}

async function storageSuite(makeHost) {
  const host = makeHost();
  const write = await host.execute({
    id: 1, kind: "Write", class: "UserState", durability: "Flush",
    path: "baseoa/q3config.cfg", bytes: new TextEncoder().encode("seta x 1"),
  });
  assert.equal(write.result.ok, true);
  assert.equal(write.result.value.type, "Written");
  // Atomic replace roundtrip (cache roundtrip leg).
  await host.execute({
    id: 2, kind: "Write", class: "UserState", durability: "Flush",
    path: "baseoa/q3config.cfg", bytes: new TextEncoder().encode("seta x 2"),
  });
  const read = await host.execute({
    id: 3, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "baseoa/q3config.cfg",
  });
  assert.equal(new TextDecoder().decode(read.result.value.bytes), "seta x 2");
  // Append then flush, the streamed log shape.
  await host.execute({
    id: 4, kind: "Append", class: "UserState", durability: "BestEffort",
    path: "baseoa/qconsole.log", bytes: new TextEncoder().encode("a\n"),
  });
  await host.execute({
    id: 5, kind: "Append", class: "UserState", durability: "BestEffort",
    path: "baseoa/qconsole.log", bytes: new TextEncoder().encode("b\n"),
  });
  const flush = await host.execute({
    id: 6, kind: "Flush", class: "UserState", durability: "Flush",
    path: "baseoa/qconsole.log",
  });
  assert.equal(flush.result.value.type, "Written");
  const log = await host.execute({
    id: 7, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "baseoa/qconsole.log",
  });
  assert.equal(new TextDecoder().decode(log.result.value.bytes), "a\nb\n");
  // Listing is bytewise, exact case.
  for (const [id, name] of [[8, "b.pk3"], [9, "A.pk3"], [10, "a.pk3"]]) {
    await host.execute({
      id, kind: "Write", class: "PackCache", durability: "BestEffort",
      path: `baseoa/${name}`, bytes: new Uint8Array([1]),
    });
  }
  const list = await host.execute({
    id: 11, kind: "List", class: "PackCache", durability: "BestEffort",
    path: "baseoa",
  });
  assert.deepEqual(list.result.value.names, ["A.pk3", "a.pk3", "b.pk3"]);
  // Missing read and path escape are values, not throws.
  const missing = await host.execute({
    id: 12, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "baseoa/nope.cfg",
  });
  assert.equal(missing.result.error, "NotFound");
  const escape = await host.execute({
    id: 13, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "../secret",
  });
  assert.equal(escape.result.error, "Denied");
  const quota = await host.execute({
    id: 14, kind: "Quota", class: "UserState", durability: "BestEffort",
    path: "baseoa",
  });
  assert.equal(quota.result.value.type, "Quota");
  await host.execute({
    id: 15, kind: "Delete", class: "UserState", durability: "BestEffort",
    path: "baseoa/qconsole.log",
  });
  const gone = await host.execute({
    id: 16, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "baseoa/qconsole.log",
  });
  assert.equal(gone.result.error, "NotFound");
  return host;
}

test("storage contract: memory backend", async () => {
  await storageSuite(() => createMemoryStorageHost({ persisted: true }));
});

test("storage contract: OPFS backend over fake handles", async () => {
  const { navigator } = fakeOpfsNavigator(true);
  const host = await storageSuite(() => createOpfsStorageHost({ navigator }));
  const fact = await host.persistence();
  assert.equal(fact.type, "StoragePersistence");
  assert.equal(fact.persistent, true);
  assert.equal(fact.quotaBytes, 1000000);
});

test("persist denial is a capability fact", async () => {
  const { navigator } = fakeOpfsNavigator(false);
  const host = createOpfsStorageHost({ navigator });
  const fact = await host.persistence();
  assert.equal(fact.persistent, false);
});

// A response whose body arrives in the given chunks.
function chunkedResponse(chunks, { length } = {}) {
  const total = length ?? chunks.reduce((n, c) => n + c.length, 0);
  let at = 0;
  return {
    ok: true,
    status: 200,
    headers: { get: (name) => name === "content-length" ? String(total) : null },
    body: {
      getReader: () => ({
        read: async () => at < chunks.length
          ? { done: false, value: chunks[at++] }
          : { done: true },
      }),
    },
  };
}

function packRequest(id, kind, extra = {}) {
  return {
    id, kind, class: "PackCache", durability: "BestEffort",
    path: "baseoa/pak9.pk3", url: "https://assets.example/pak9.pk3", ...extra,
  };
}

test("pack fetch answers a handle, streams once, then opens without the network", async () => {
  let fetches = 0;
  const host = createMemoryStorageHost({
    fetch: async () => {
      fetches++;
      return chunkedResponse([Uint8Array.of(9, 8), Uint8Array.of(7, 6)]);
    },
  });
  const progress = [];
  const first = await host.execute(
    packRequest(1, "Fetch", { checksum: "deadbeef" }),
    (p) => progress.push(p),
  );
  assert.equal(first.result.ok, true);
  assert.deepEqual(first.result.value, { type: "Pack", handle: 1, sizeBytes: 4, persisted: false });
  assert.deepEqual(progress, [
    { id: 1, receivedBytes: 2, totalBytes: 4 },
    { id: 1, receivedBytes: 4, totalBytes: 4 },
  ]);
  assert.deepEqual([...host.blobs.get("packs/deadbeef/pak9.pk3")], [9, 8, 7, 6]);
  // Range reads: inside, at the end, past the end, bad handle.
  const dst = new Uint8Array(3);
  assert.equal(host.readRange(1, 1n, dst), 3);
  assert.deepEqual([...dst], [8, 7, 6]);
  assert.equal(host.readRange(1, 3n, dst), 1, "short at the end of the pack");
  assert.equal(host.readRange(1, 4n, dst), 0);
  assert.equal(host.readRange(1, 5n, dst), -2);
  assert.equal(host.readRange(77, 0n, dst), -1);
  // A second fetch of the same pack is the same handle, no network.
  const second = await host.execute(packRequest(2, "Fetch", { checksum: "deadbeef" }));
  assert.equal(second.result.value.handle, 1);
  assert.equal(fetches, 1);
  // Release closes the handle; the file stays, so a later fetch
  // opens it again without a download.
  const released = await host.execute(packRequest(3, "ReleasePack", { checksum: "deadbeef" }));
  assert.equal(released.result.ok, true);
  assert.equal(host.readRange(1, 0n, dst), -1);
  const again = await host.execute(packRequest(4, "Fetch", { checksum: "deadbeef" }));
  assert.equal(again.result.ok, true);
  assert.equal(again.result.value.type, "Pack");
  assert.equal(fetches, 1);
  // Releasing what is not open is loud.
  const twice = await host.execute(packRequest(5, "ReleasePack", { checksum: "nope" }));
  assert.equal(twice.result.error, "Failed");
  assert.match(twice.result.message, /no open pack for packs\/nope\/pak9\.pk3/);
});

test("missing pak fetch reports HttpStatus; cancel reports Cancelled", async () => {
  const missing = createMemoryStorageHost({
    fetch: async () => ({ ok: false, status: 404, headers: { get: () => null } }),
  });
  const result = await missing.execute({
    id: 1, kind: "Fetch", class: "PackCache", durability: "BestEffort",
    path: "pak9.pk3", url: "https://assets.example/pak9.pk3",
  });
  assert.equal(result.result.error, "HttpStatus");
  assert.equal(result.result.status, 404);

  const slow = createMemoryStorageHost({
    fetch: (url, { signal }) =>
      new Promise((resolve, reject) => {
        signal.addEventListener("abort", () => {
          const err = new Error("aborted");
          err.name = "AbortError";
          reject(err);
        });
      }),
  });
  const pending = slow.execute({
    id: 7, kind: "Fetch", class: "PackCache", durability: "BestEffort",
    path: "pak9.pk3", url: "https://assets.example/pak9.pk3",
  });
  assert.equal(slow.cancel(7), true);
  assert.equal((await pending).result.error, "Cancelled");
});

test("memory quota refusal carries sizes", async () => {
  const host = createMemoryStorageHost({ quotaBytes: 4 });
  const result = await host.execute({
    id: 1, kind: "Write", class: "UserState", durability: "Flush",
    path: "baseoa/q3config.cfg", bytes: new Uint8Array(8),
  });
  assert.equal(result.result.error, "QuotaExceeded");
  assert.equal(result.result.neededBytes, 8);
});

test("demo sink streams to download, supplied demo reads back", async () => {
  let downloaded = null;
  const sink = createDemoDownloadSink("match.dm_71", {
    download: (blob, name) => { downloaded = { blob, name }; },
  });
  sink.append(new Uint8Array([1, 2]));
  sink.append(new Uint8Array([3]));
  assert.equal(sink.bytesWritten(), 3);
  assert.deepEqual(sink.finish(), { name: "match.dm_71", bytes: 3 });
  assert.equal(downloaded.name, "match.dm_71");
  assert.equal(downloaded.blob.size, 3);
  const supplied = await readSuppliedDemo({
    name: "match.dm_71",
    arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer,
  });
  assert.deepEqual([...supplied.bytes], [1, 2, 3]);
});

test("browser host drains storage completions and persistence fact", async () => {
  const storage = createMemoryStorageHost({ persisted: false });
  const { host } = makeHost({ options: { storage } });
  await host.execute({
    type: "Storage",
    request: {
      id: 5, kind: "Write", class: "UserState", durability: "Flush",
      path: "baseoa/q3config.cfg", bytes: new Uint8Array([1]),
    },
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  const frame = host.drainFrame(1000);
  assert.equal(frame.storage.length, 1);
  assert.equal(frame.storage[0].id, 5);
  assert.equal(frame.storage[0].result.value.persisted, false);
  assert.ok(frame.events.some((event) => event.type === "StoragePersistence"));
  host.detach();
});

// Host-entry flip legs: GL imports, DMA position, gamma
// final pass, Mumble product path, Present as swap.
import {
  GL_IMPORT_NAMES,
  createGammaFinalPass,
  createGlImportModule,
  dmaPosition,
  gammaPostprocessValues,
} from "./host.js";
import { readFileSync } from "node:fs";

test("gl import module covers exactly the target allowlist gl group", () => {
  const allow = readFileSync(new URL("../rust/host-imports-target.txt", import.meta.url), "utf8")
    .split("\n").filter((l) => l.startsWith("gl.")).map((l) => l.slice(3));
  assert.deepEqual([...GL_IMPORT_NAMES].sort(), allow.sort());
  const calls = [];
  const fake = new Proxy({}, { get: (_t, name) => (...args) => { calls.push([name, ...args]); return { name }; } });
  const memory = { buffer: new ArrayBuffer(4096) };
  const mod = createGlImportModule({ gl: fake, memory });
  assert.deepEqual(Object.keys(mod).sort(), [...GL_IMPORT_NAMES].sort());
  const prog = mod.glCreateProgram();
  const shader = mod.glCreateShader(0x8b31);
  assert.ok(prog > 0 && shader > 0); // per-kind tables, as C name spaces
  mod.glAttachShader(prog, shader);
  mod.glUseProgram(0);
  mod.glViewport(0, 0, 800, 600);
  assert.ok(calls.some((c) => c[0] === "viewport" && c[3] === 800));
  // String and gen legs read and write module memory.
  const mem = new Uint8Array(memory.buffer);
  mem.set(new TextEncoder().encode("uTex\0"), 64);
  const loc = mod.glGetUniformLocation(prog, 64);
  assert.ok(loc > 0);
  mod.glGenBuffers(2, 128);
  const ids = new Uint32Array(memory.buffer, 128, 2);
  assert.ok(ids[0] > 0 && ids[1] > ids[0]);
  mod.glDeleteBuffers(2, 128);
  mod.glBindBuffer(0x8892, ids[0]);
  assert.ok(calls.some((c) => c[0] === "bindBuffer" && c[2] === null));
  // Deleted handle slots recycle so repeated buffer churn stays bounded.
  mod.glGenBuffers(2, 128);
  assert.ok(ids[0] <= 2 && ids[1] <= 2 && ids[0] !== ids[1]);
});

test("gl upload calls pass direct views over non-shared wasm memory", () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const views = [];
  const gl = createGlImportModule({
    memory,
    gl: {
      createProgram: () => ({}),
      getUniformLocation: () => ({}),
      bufferData: (_t, data) => views.push(data.buffer),
      uniformMatrix4fv: (_loc, _tr, data) => views.push(data.buffer),
    },
  });
  const prog = gl.glCreateProgram();
  new Uint8Array(memory.buffer).set(new TextEncoder().encode("uMvp\0"), 64);
  const loc = gl.glGetUniformLocation(prog, 64);
  gl.glBufferData(0x8892, 64, 128, 0x88e0);
  gl.glUniformMatrix4fv(loc, 1, 0, 256);
  assert.deepEqual(views, [memory.buffer, memory.buffer]);
});

test("dma position folds played frames into the ring in samples", () => {
  assert.deepEqual(dmaPosition({ playedFrames: 0, ringFrames: 4096 }), { frame: 0, dmaPos: 0, wraps: 0 });
  assert.deepEqual(dmaPosition({ playedFrames: 4097, ringFrames: 4096 }), { frame: 1, dmaPos: 2, wraps: 1 });
  assert.deepEqual(dmaPosition({ playedFrames: 100, ringFrames: 0 }), { frame: 0, dmaPos: 0, wraps: 0 });
});

test("gamma values mirror Rust and final pass skips neutral", () => {
  assert.equal(gammaPostprocessValues(1, 1).enabled, false);
  assert.equal(gammaPostprocessValues(2, 1).exponent, 0.5);
  assert.equal(gammaPostprocessValues(99, 1).exponent, 1 / 3);
  const calls = [];
  const fake = new Proxy({ VERTEX_SHADER: 1, FRAGMENT_SHADER: 2, TEXTURE0: 3, TEXTURE_2D: 4, FRAMEBUFFER: 5, TRIANGLES: 4 },
    { get: (t, name) => name in t ? t[name] : (...args) => { calls.push([name, ...args]); return {}; } });
  const pass = createGammaFinalPass(fake);
  assert.equal(pass.apply({}, 800, 600, 1, 1).applied, false);
  assert.equal(calls.length, 0);
  assert.equal(pass.apply({}, 800, 600, 1.6, 1).applied, true);
  assert.ok(calls.some((c) => c[0] === "drawArrays"));
  assert.ok(calls.some((c) => c[0] === "uniform1f" && Math.abs(c[2] - 1 / 1.6) < 1e-9));
});

// Composition slice: whole FrameInput crosses the wire,
// subsystems settle live, host requests cross back.
import { decodeHostRequests, encodeFrameInput } from "./host.js";

test("queueFrame settles composition and takeRequests decodes", async () => {
  const host = await load();
  const settled = host.queueFrame({
    nowMs: 16,
    hiddenMs: 0,
    gamepadsRevealed: false,
    events: [
      {
        type: "GlContextCreated",
        capabilities: {
          versionMajor: 3, versionMinor: 0, maxTextureSize: 8192,
          maxTextureUnits: 16, anisotropicFiltering: true,
          floatColorBuffer: true, depthTexture: true, extensions: [],
        },
        canvas: { width: 640, height: 480, scaleMilli: 1000 },
      },
      {
        type: "AudioOutputOpened",
        config: { sampleRate: 48000, channels: 2 },
        latencyMs: 10,
      },
      { type: "Key", key: 97, down: true, repeat: false, timeMs: 16 },
      { type: "MouseMotion", dx: 5, dy: -2, timeMs: 16 },
    ],
    controllers: [{
      id: 0, connected: true, mapping: "Standard",
      buttonCount: 17, axisCount: 4, buttons: 0,
      axes: [0, 0, 0, 0], triggers: [0, 0],
    }],
    storage: [{
      id: 7,
      result: { ok: true, value: { bytes: Uint8Array.of(1, 2, 3) } },
    }],
    storageProgress: [],
    random: [{ id: 3, bytes: Uint8Array.of(9, 9) }],
  });
  assert.ok(settled > 0);
  host.noteDma(2048);
  const requests = host.takeRequests();
  const types = requests.map((r) => r.type);
  assert.ok(types.includes("Present"), types.join(","));
  assert.ok(types.includes("Gamma"), types.join(","));
  assert.ok(types.includes("SubmitAudio"), types.join(","));
  const gamma = requests.find((r) => r.type === "Gamma");
  assert.equal(typeof gamma.exponent, "number");
  const audio = requests.find((r) => r.type === "SubmitAudio");
  // The whole repaint, from the 50 ms pre-step past the play
  // position (the mix ran at position 0), at its place in the ring.
  assert.equal(audio.ringFrame, 2400);
  assert.ok(audio.samples.length > 2048, String(audio.samples.length));
  // Second take is empty: requests drain once.
  assert.deepEqual(host.takeRequests(), []);
  host.destroy();
});

test("wire codec refuses unknown shapes loudly", () => {
  assert.throws(
    () => encodeFrameInput({ events: [{ type: "Nope" }] }),
    /unknown event type/,
  );
  assert.throws(
    () => decodeHostRequests(Uint8Array.of(0x49, 0x44, 0x54, 0x33, 1, 1, 0, 0, 0, 99)),
    /unknown tag 99/,
  );
  assert.throws(() => decodeHostRequests(Uint8Array.of(1, 2, 3)), /bad magic/);
});

// Pack contract surface (#168 slice 2). The hex strings are the
// same bytes rust/host-web/src/wire.rs pins, so the Rust encoder
// and this decoder/encoder cannot drift apart.
const PACK_FRAME_HEX =
  "4944543301010000000000000000000000000000000001000000020000000000000001050300000000f2052a01000000010000000000000000";
const RELEASE_REQUEST_HEX =
  "49445433010100000001070000000000000008000005000000702e706b330000000001020000006162";
const fromHex = (hex) => Uint8Array.from(hex.match(/../g), (b) => parseInt(b, 16));
const toHex = (bytes) => [...bytes].map((b) => b.toString(16).padStart(2, "0")).join("");

test("StorageValue::Pack encodes as tag 5 with a 64-bit size", () => {
  const bytes = encodeFrameInput({
    nowMs: 1,
    gamepadsRevealed: false,
    storage: [{
      id: 2,
      result: {
        ok: true,
        value: { type: "Pack", handle: 3, sizeBytes: 5_000_000_000, persisted: true },
      },
    }],
  });
  assert.equal(toHex(bytes), PACK_FRAME_HEX);
  // Existing values keep their tags: Written (2) still has persisted.
  const written = encodeFrameInput({
    nowMs: 1,
    gamepadsRevealed: false,
    storage: [{ id: 2, result: { ok: true, value: { type: "Written", persisted: true } } }],
  });
  // ok flag, tag 2, persisted, then empty progress and random lists.
  assert.ok(toHex(written).endsWith("01" + "02" + "01" + "00000000" + "00000000"));
});

test("ReleasePack requests decode with and without an expected checksum", () => {
  const [release] = decodeHostRequests(fromHex(RELEASE_REQUEST_HEX));
  assert.equal(release.type, "Storage");
  assert.deepEqual(
    { ...release.request, bytes: [...release.request.bytes] },
    {
      id: 7, kind: "ReleasePack", class: "PackCache", durability: "BestEffort",
      path: "p.pk3", bytes: [], checksum: "ab",
    },
  );
  // The same request without a checksum ends in one zero flag.
  const bare = fromHex(RELEASE_REQUEST_HEX).slice(0, -6);
  bare[bare.length - 1] = 0;
  const [plain] = decodeHostRequests(bare);
  assert.equal(plain.request.kind, "ReleasePack");
  assert.equal(plain.request.checksum, null);
  // Truncating the checksum is an error, not a silent null.
  assert.throws(
    () => decodeHostRequests(fromHex(RELEASE_REQUEST_HEX).slice(0, -1)),
    /truncated/,
  );
});

test("pack completions and persistence facts settle through the wasm", async () => {
  const host = await load();
  host.queueFrame({
    nowMs: 16,
    hiddenMs: 0,
    gamepadsRevealed: false,
    events: [
      { type: "StoragePersistence", persistent: false, usageBytes: 10, quotaBytes: 1000 },
    ],
    // No request is pending under id 2: the wasm must still decode
    // the Pack value and ignore the stray completion.
    storage: [{
      id: 2,
      result: {
        ok: true,
        value: { type: "Pack", handle: 3, sizeBytes: 5_000_000_000, persisted: true },
      },
    }],
  });
  const logs = host.takeRequests().filter((r) => r.type === "Log").map((r) => r.text);
  assert.ok(
    logs.includes(
      "raw page: storage persistence denied; the browser may evict saved settings and cached packs (10 of 1000 bytes used)",
    ),
    logs.join("\n"),
  );
  host.destroy();
});

test("pack requests key by expected checksum", async () => {
  const host = createMemoryStorageHost({ persisted: true });
  const request = (id, kind, extra = {}) => ({
    id, kind, class: "PackCache", durability: "BestEffort",
    path: "baseoa/pak0.pk3", ...extra,
  });
  const wrote = await host.execute(
    request(1, "Write", { bytes: Uint8Array.of(7), checksum: "1234" }),
  );
  assert.equal(wrote.result.ok, true);
  // Only the same checksum finds it; a checksum-less read is the
  // old unkeyed path and sees nothing.
  const same = await host.execute(request(2, "Read", { checksum: "1234" }));
  assert.deepEqual([...same.result.value.bytes], [7]);
  const other = await host.execute(request(3, "Read", { checksum: "9999" }));
  assert.equal(other.result.error, "NotFound");
  const unkeyed = await host.execute(request(4, "Read"));
  assert.equal(unkeyed.result.error, "NotFound");
  const names = await host.execute(request(5, "List", { path: "x", checksum: "1234" }));
  assert.equal(names.result.ok, true);
  // A checksum is one word-character segment, and only for packs.
  for (const checksum of ["../x", "a/b", ""]) {
    const bad = await host.execute(request(6, "Read", { checksum }));
    assert.equal(bad.result.error, "Denied", checksum);
  }
  const user = await host.execute({
    id: 7, kind: "Read", class: "UserState", durability: "BestEffort",
    path: "baseoa/q3config.cfg", checksum: "1234",
  });
  assert.equal(user.result.error, "Denied");
});

test("audio, capture, random, and endpoint requests settle", async () => {
  const submitted = [];
  let closedEndpoints = [];
  const { host } = makeHost({
    options: {
      audioOutput: async (config) => ({
        sampleRate: config.sampleRate,
        channels: config.channels,
        submit: (floats) => submitted.push([...floats]),
        latencySeconds: () => 0.01,
        underruns: () => 0,
        dmaPosition: () => 0,
        close: async () => {},
      }),
      audioCapture: async ({ onArrival }) => {
        onArrival({ samples: Float32Array.of(0.5, -0.5), sampleRate: 48000 });
        return { sampleRate: 48000, close: async () => {} };
      },
      randomFill: (bytes) => bytes.fill(7),
      onCloseEndpoint: async (endpoint) => {
        closedEndpoints.push(endpoint);
        return true;
      },
    },
  });
  host.drainFrame(1000);
  assert.equal(
    await host.execute({
      type: "OpenAudioOutput",
      config: { sampleRate: 48000, channels: 2 },
    }),
    true,
  );
  assert.equal(
    await host.execute({ type: "SubmitAudio", samples: [16384, -16384] }),
    true,
  );
  assert.deepEqual(submitted, [[0.5, -0.5]]);
  assert.equal(
    await host.execute({ type: "SetAudioCapture", enabled: true }),
    true,
  );
  assert.equal(await host.execute({ type: "Random", id: 9, len: 4 }), true);
  assert.equal(
    await host.execute({ type: "CloseEndpoint", endpoint: 5 }),
    true,
  );
  assert.deepEqual(closedEndpoints, [5]);
  const frame = host.drainFrame(1016);
  const types = frame.events.map((event) => event.type);
  assert.ok(types.includes("AudioOutputOpened"), types.join(","));
  assert.ok(types.includes("AudioCaptureStarted"), types.join(","));
  const capture = frame.events.find(
    (event) => event.type === "AudioCaptureFrames",
  );
  assert.deepEqual(capture.samples, [16384, -16384]);
  assert.ok(types.includes("EndpointStateChanged"), types.join(","));
  assert.deepEqual(
    frame.random.map((r) => [r.id, [...r.bytes]]),
    [[9, [7, 7, 7, 7]]],
  );
  assert.equal(
    await host.execute({ type: "SetAudioCapture", enabled: false }),
    true,
  );
  assert.equal(await host.execute({ type: "CloseAudioOutput" }), true);
  const closing = host.drainFrame(1032).events.map((event) => event.type);
  assert.ok(closing.includes("AudioCaptureEnded"), closing.join(","));
  assert.ok(closing.includes("AudioOutputClosed"), closing.join(","));
  host.detach();
});

test("a panic logs its message and location, even out of memory", async () => {
  const lines = [];
  const host = await loadHost(await readFile(wasmPath), {
    log: {
      write(ptr, len) {
        const bytes = new Uint8Array(host.memory.buffer, ptr, len);
        lines.push(new TextDecoder().decode(bytes));
      },
    },
  });
  // Use up the heap, down to blocks smaller than a step needs.
  for (let size = 2 ** 30; size >= 16; size /= 2) {
    try {
      for (;;) host.alloc(size);
    } catch {
      // Refused: try the next smaller size.
    }
  }
  assert.throws(() => host.stepEngine(0), WebAssembly.RuntimeError);
  assert.equal(lines.length, 1);
  assert.match(lines[0], /^host-web: panicked at \S+:\d+:\d+:\nmemory allocation of \d+ bytes failed$/);
});

test("texture uploads read only the pixels their format holds", () => {
  const memory = new WebAssembly.Memory({ initial: 1 });
  const end = memory.buffer.byteLength;
  const sent = [];
  const gl = createGlImportModule({
    memory,
    gl: {
      pixelStorei() {},
      texImage2D: (...args) => sent.push(args.at(-1).length),
      texSubImage2D: (...args) => sent.push(args.at(-1).length),
    },
  });
  const [RGB, RGBA, BYTE, UNPACK_ALIGNMENT] = [0x1907, 0x1908, 0x1401, 0x0cf5];
  // An RGB image in the last bytes of memory: three per pixel.
  gl.glPixelStorei(UNPACK_ALIGNMENT, 1);
  gl.glTexImage2D(0, 0, RGB, 4, 2, 0, RGB, BYTE, end - 24);
  gl.glTexSubImage2D(0, 0, 0, 0, 4, 2, RGB, BYTE, end - 24);
  gl.glTexImage2D(0, 0, RGBA, 4, 2, 0, RGBA, BYTE, end - 32);
  // Rows of six bytes pad to eight under the default alignment,
  // except the last.
  gl.glPixelStorei(UNPACK_ALIGNMENT, 4);
  gl.glTexImage2D(0, 0, RGB, 2, 2, 0, RGB, BYTE, end - 14);
  assert.deepEqual(sent, [24, 24, 32, 14]);
});

test("appends to one file issued together keep their order", async () => {
  // OPFS as the browser has it: a writable works on a copy of
  // the file and swaps it in on close, so overlapping appends
  // lose each other's bytes.
  const files = new Map();
  const handle = (name) => ({
    async getFile() {
      const bytes = files.get(name) ?? new Uint8Array();
      return { size: bytes.length, arrayBuffer: async () => bytes.slice().buffer };
    },
    async createWritable({ keepExistingData }) {
      let data = [...(keepExistingData ? files.get(name) ?? [] : [])];
      let at = 0;
      return {
        async seek(to) { at = to; },
        async write(bytes) { data.splice(at, bytes.length, ...bytes); },
        async close() { files.set(name, Uint8Array.from(data)); },
      };
    },
  });
  const dir = {
    getDirectoryHandle: async () => dir,
    getFileHandle: async (name) => handle(name),
  };
  const host = createOpfsStorageHost({
    navigator: { storage: { getDirectory: async () => dir } },
  });
  const append = (id, text) => host.execute({
    id, kind: "Append", class: "UserState", durability: "BestEffort",
    path: "demos/a.dm_71", bytes: new TextEncoder().encode(text),
  });
  await Promise.all([append(1, "one "), append(2, "two "), append(3, "three")]);
  assert.equal(new TextDecoder().decode(files.get("a.dm_71")), "one two three");
});

// ---- pack storage in a worker: OPFS sync access handles ----

const opfsPack = (navigator, extra = {}) => createOpfsStorageHost({
  navigator, lockRetries: 2, lockRetryMs: 1, ...extra,
});

test("OPFS pack: streams to a temp file, renames, reads by range, reopens warm", async () => {
  const { root, navigator } = fakeOpfsNavigator(true);
  let fetches = 0;
  const payload = Uint8Array.from({ length: 300 }, (_, i) => i & 255);
  const host = opfsPack(navigator, {
    fetch: async () => {
      fetches++;
      return chunkedResponse([payload.slice(0, 100), payload.slice(100, 250), payload.slice(250)]);
    },
  });
  await host.persistence();
  const progress = [];
  const first = await host.execute(packRequest(1, "Fetch"), (p) => progress.push(p.receivedBytes));
  assert.equal(first.result.ok, true, JSON.stringify(first.result));
  assert.deepEqual(first.result.value, { type: "Pack", handle: 1, sizeBytes: 300, persisted: true });
  assert.deepEqual(progress, [100, 250, 300]);
  // Whole and in place; no temp file left in the pack folder.
  const dir = root.dirs.get("packs").dirs.get("baseoa");
  assert.deepEqual([...dir.files.keys()], ["pak9.pk3"]);
  const dst = new Uint8Array(50);
  assert.equal(host.readRange(1, 125n, dst), 50);
  assert.deepEqual([...dst], [...payload.subarray(125, 175)]);
  // A new executor over the same storage (the next boot): zero
  // network, the file is opened and nothing else.
  host.closeAll();
  const warm = opfsPack(navigator, { fetch: async () => { throw new Error("network used"); } });
  const second = await warm.execute(packRequest(2, "Fetch"));
  assert.equal(second.result.ok, true, JSON.stringify(second.result));
  assert.equal(second.result.value.sizeBytes, 300);
  assert.equal(fetches, 1);
  // Release closes the access handle, so the file can be replaced.
  assert.equal(dir.locks.get("pak9.pk3").count, 1);
  await warm.execute(packRequest(3, "ReleasePack"));
  assert.equal(dir.locks.get("pak9.pk3").count, 0);
});

test("OPFS pack: a short body leaves no pack and no temp file", async () => {
  const { root, navigator } = fakeOpfsNavigator(false);
  const host = opfsPack(navigator, {
    fetch: async () => chunkedResponse([Uint8Array.of(1, 2, 3)], { length: 10 }),
  });
  const result = await host.execute(packRequest(1, "Fetch"));
  assert.equal(result.result.ok, false);
  assert.equal(result.result.error, "Network");
  const dir = root.dirs.get("packs").dirs.get("baseoa");
  assert.deepEqual([...dir.files.keys()], []);
});

test("OPFS pack: quota refusal fails loudly with exact numbers, nothing held", async () => {
  const { root, navigator } = fakeOpfsNavigator(false, { capacityBytes: 150, quota: 1000 });
  const errors = [];
  const original = console.error;
  console.error = (...args) => errors.push(args.join(" "));
  try {
    const host = opfsPack(navigator, {
      fetch: async () => chunkedResponse([new Uint8Array(100), new Uint8Array(100)]),
    });
    const result = await host.execute(packRequest(1, "Fetch"));
    assert.equal(result.result.ok, false);
    assert.equal(result.result.error, "QuotaExceeded");
    assert.equal(result.result.neededBytes, 200);
    assert.equal(result.result.availableBytes, 988);
    assert.equal(host.readRange(1, 0n, new Uint8Array(1)), -1, "no handle was given out");
  } finally {
    console.error = original;
  }
  assert.match(errors.join("\n"), /pack packs\/baseoa\/pak9\.pk3 cannot be stored: .*QuotaExceeded/);
  const dir = root.dirs.get("packs").dirs.get("baseoa");
  assert.deepEqual([...dir.files.keys()], [], "the partial temp file is removed");
});

test("OPFS pack: a second tab reads the same cache read-only", async () => {
  const { navigator } = fakeOpfsNavigator(false, { supportsModes: true });
  const fetch = async () => chunkedResponse([Uint8Array.of(1, 2, 3, 4)]);
  const one = opfsPack(navigator, { fetch });
  const two = opfsPack(navigator, { fetch: async () => { throw new Error("network used"); } });
  assert.equal((await one.execute(packRequest(1, "Fetch"))).result.ok, true);
  const second = await two.execute(packRequest(1, "Fetch"));
  assert.equal(second.result.ok, true, JSON.stringify(second.result));
  const dst = new Uint8Array(4);
  assert.equal(two.readRange(1, 0n, dst), 4);
  assert.deepEqual([...dst], [1, 2, 3, 4]);
});

test("OPFS pack: without read-only handles a locked pack is a named failure", async () => {
  const { navigator } = fakeOpfsNavigator(false, { supportsModes: false });
  const one = opfsPack(navigator, {
    fetch: async () => chunkedResponse([Uint8Array.of(1, 2, 3, 4)]),
  });
  const two = opfsPack(navigator, { fetch: async () => { throw new Error("network used"); } });
  assert.equal((await one.execute(packRequest(1, "Fetch"))).result.ok, true);
  const second = await two.execute(packRequest(1, "Fetch"));
  assert.equal(second.result.ok, false);
  assert.equal(second.result.error, "Failed");
  assert.match(second.result.message, /locked by another tab/);
  assert.match(second.result.message, /packs\/baseoa\/pak9\.pk3/);
  // Once the first tab lets go, the second can open it.
  await one.execute(packRequest(2, "ReleasePack"));
  assert.equal((await two.execute(packRequest(2, "Fetch"))).result.ok, true);
});

test("OPFS pack: without rename the temp file is copied over the target", async () => {
  const { root, navigator } = fakeOpfsNavigator(false);
  // A browser with no FileSystemFileHandle.move.
  const original = FakeFileHandle.prototype.move;
  FakeFileHandle.prototype.move = undefined;
  try {
    const payload = Uint8Array.from({ length: 70000 }, (_, i) => (i * 7) & 255);
    const host = opfsPack(navigator, { fetch: async () => chunkedResponse([payload]) });
    const result = await host.execute(packRequest(1, "Fetch"));
    assert.equal(result.result.ok, true, JSON.stringify(result.result));
    const dir = root.dirs.get("packs").dirs.get("baseoa");
    assert.deepEqual([...dir.files.keys()], ["pak9.pk3"]);
    const dst = new Uint8Array(16);
    assert.equal(host.readRange(1, 65530n, dst), 16);
    assert.deepEqual([...dst], [...payload.subarray(65530, 65546)]);
  } finally {
    FakeFileHandle.prototype.move = original;
  }
});

function silenced(fn) {
  const lines = [];
  const saved = { error: console.error, warn: console.warn };
  console.error = (...a) => lines.push(`error: ${a.join(" ")}`);
  console.warn = (...a) => lines.push(`warn: ${a.join(" ")}`);
  const done = () => { console.error = saved.error; console.warn = saved.warn; };
  return fn(lines).finally(done);
}

const sizedRequest = (id, path, checksum) => ({
  id, kind: "Fetch", class: "PackCache", durability: "BestEffort",
  path, url: `/${path}`, ...(checksum ? { checksum } : {}),
});

test("OPFS unavailable: an explicit error, nothing held in memory", async () => {
  await silenced(async (lines) => {
    const host = createOpfsStorageHost({
      navigator: { storage: {} },
      fetch: async () => chunkedResponse([Uint8Array.of(1, 2, 3)]),
    });
    const result = await host.execute(packRequest(1, "Fetch"));
    assert.equal(result.result.ok, false);
    assert.equal(result.result.error, "Unavailable");
    assert.match(result.result.message, /OPFS is unavailable/);
    assert.equal(host.readRange(1, 0n, new Uint8Array(1)), -1, "no handle, no bytes in memory");
    assert.match(lines.join("\n"), /error: pack packs\/baseoa\/pak9\.pk3 cannot be stored: .*OPFS is unavailable/);
    await assert.rejects(host.persistence(), /OPFS is unavailable/);
  });
});

test("OPFS quota: a stale checksum copy of the same pack is evicted, the download retried", async () => {
  // Room for one 100-byte pack and a little: the old version must go.
  const { root, navigator } = fakeOpfsNavigator(false, { totalCapacityBytes: 150, quota: 150 });
  const old = await root.getDirectoryHandle("packs", { create: true });
  const oldDir = await old.getDirectoryHandle("oldsum", { create: true });
  oldDir.files.set("pak9.pk3", new Uint8Array(100));
  let downloads = 0;
  await silenced(async (lines) => {
    const host = opfsPack(navigator, {
      fetch: async () => { downloads++; return chunkedResponse([new Uint8Array(60), new Uint8Array(40)], { length: 100 }); },
    });
    const result = await host.execute(sizedRequest(1, "baseoa/pak9.pk3", "newsum"));
    assert.equal(result.result.ok, true, JSON.stringify(result.result));
    assert.equal(result.result.value.sizeBytes, 100);
    assert.equal(downloads, 2, "one refused attempt, one retry");
    assert.equal(oldDir.files.has("pak9.pk3"), false, "the stale version is gone");
    const warning = lines.find((l) => l.startsWith("warn:"));
    assert.match(warning, /needs 100 bytes/);
    assert.match(warning, /evicted 1 stale pack\(s\), 100 bytes: packs\/oldsum\/pak9\.pk3/);
  });
  assert.equal(root.dirs.get("packs").dirs.get("newsum").files.get("pak9.pk3").length, 100);
});

test("OPFS quota: packs this session asked for are never evicted, a pack that cannot fit fails with numbers", async () => {
  const { root, navigator } = fakeOpfsNavigator(false, { totalCapacityBytes: 150, quota: 1000 });
  await silenced(async (lines) => {
    const host = opfsPack(navigator, {
      fetch: async () => chunkedResponse([new Uint8Array(100)], { length: 100 }),
    });
    assert.equal((await host.execute(sizedRequest(1, "baseoa/a.pk3"))).result.ok, true);
    // b needs room a holds. a is in this session's working set.
    const refused = await host.execute(sizedRequest(2, "baseoa/b.pk3"));
    assert.equal(refused.result.ok, false);
    assert.equal(refused.result.error, "QuotaExceeded");
    assert.equal(refused.result.neededBytes, 100);
    assert.equal(refused.result.availableBytes, 988);
    assert.equal(root.dirs.get("packs").dirs.get("baseoa").files.has("a.pk3"), true, "a was kept");
    assert.deepEqual([...root.dirs.get("packs").dirs.get("baseoa").files.keys()], ["a.pk3"], "no temp left");
    assert.equal(host.readRange(2, 0n, new Uint8Array(1)), -1, "b holds no memory-backed copy");
    assert.match(lines.join("\n"), /pack packs\/baseoa\/b\.pk3 cannot be stored: .*"neededBytes":100/);
  });
});

test("OPFS quota: an unrequested pack of another name is evicted when the same-name tier has none", async () => {
  const { root, navigator } = fakeOpfsNavigator(false, { totalCapacityBytes: 150, quota: 150 });
  const baseoa = await (await root.getDirectoryHandle("packs", { create: true })).getDirectoryHandle("baseoa", { create: true });
  baseoa.files.set("leftover.pk3", new Uint8Array(100));
  await silenced(async (lines) => {
    const host = opfsPack(navigator, {
      fetch: async () => chunkedResponse([new Uint8Array(100)], { length: 100 }),
    });
    assert.equal((await host.execute(sizedRequest(1, "baseoa/new.pk3"))).result.ok, true);
    assert.match(lines.join("\n"), /evicted 1 stale pack\(s\), 100 bytes: packs\/baseoa\/leftover\.pk3/);
  });
  assert.deepEqual([...baseoa.files.keys()].sort(), ["new.pk3"]);
});

test("OPFS quota: a stale pack another tab holds is skipped, not forced", async () => {
  const { root, navigator } = fakeOpfsNavigator(false, { totalCapacityBytes: 150, quota: 150 });
  const baseoa = await (await root.getDirectoryHandle("packs", { create: true })).getDirectoryHandle("baseoa", { create: true });
  baseoa.files.set("held.pk3", new Uint8Array(100));
  // The other tab's open handle: removal now throws as the browser does.
  const realRemove = baseoa.removeEntry.bind(baseoa);
  baseoa.removeEntry = async (name) => {
    if (name === "held.pk3") {
      const err = new Error("held open");
      err.name = "NoModificationAllowedError";
      throw err;
    }
    return realRemove(name);
  };
  await silenced(async () => {
    const host = opfsPack(navigator, {
      fetch: async () => chunkedResponse([new Uint8Array(100)], { length: 100 }),
    });
    const result = await host.execute(sizedRequest(1, "baseoa/new.pk3"));
    assert.equal(result.result.ok, false);
    assert.equal(result.result.error, "QuotaExceeded");
  });
  assert.equal(baseoa.files.has("held.pk3"), true);
});

test("pack reads: a short answer, an I/O error, and a bad range are codes, not crashes", async () => {
  const host = createMemoryStorageHost({ persisted: true });
  await host.execute({ id: 1, kind: "Write", class: "PackCache", durability: "BestEffort", path: "baseoa/p.pk3", bytes: Uint8Array.of(1, 2, 3, 4) });
  const fetched = await host.execute({ id: 2, kind: "Fetch", class: "PackCache", durability: "BestEffort", path: "baseoa/p.pk3" });
  assert.equal(fetched.result.ok, true, JSON.stringify(fetched.result));
  const handle = fetched.result.value.handle;
  assert.equal(host.readRange(handle, 9n, new Uint8Array(1)), -2, "past the end");
  assert.equal(host.readRange(handle, -1n, new Uint8Array(1)), -2, "negative offset");
  assert.equal(host.readRange(99, 0n, new Uint8Array(1)), -1, "unknown handle");
  assert.equal(host.readRange(handle, 2n, new Uint8Array(8)), 2, "clamped to the pack");
  // An access handle whose read throws (NotReadableError, detached file).
  const { navigator } = fakeOpfsNavigator(false);
  const opfs = opfsPack(navigator, { fetch: async () => chunkedResponse([Uint8Array.of(1, 2, 3, 4)]) });
  const got = await opfs.execute(packRequest(1, "Fetch"));
  const dir = (await navigator.storage.getDirectory()).dirs.get("packs").dirs.get("baseoa");
  const realGet = dir.files.get.bind(dir.files);
  dir.files.get = () => { throw new Error("NotReadableError"); };
  assert.equal(opfs.readRange(got.result.value.handle, 0n, new Uint8Array(2)), -3);
  dir.files.get = realGet;
});

test("a pack is never served as bytes from the executor path", async () => {
  const host = createMemoryStorageHost({
    fetch: async () => chunkedResponse([Uint8Array.of(5)]),
  });
  const result = await host.execute(packRequest(1, "Fetch"));
  assert.equal(result.result.value.type, "Pack");
  assert.equal(result.result.value.bytes, undefined);
});

test("worker-side attach: size from the main thread, DOM requests forwarded, no storage on the page", async () => {
  const sent = [];
  const sizes = [];
  let size = { width: 800, height: 600, scaleMilli: 2000 };
  const canvas = new FakeCanvas();
  const queued = [];
  const { host } = makeHost({
    canvas,
    options: {
      sizeSource: () => size,
      forward: { types: new Set(["SetCursor", "SubmitAudio"]), send: (r) => sent.push(r) },
    },
  });
  // The worker host applies the size to its canvas and never
  // queues a Resize of its own.
  assert.equal(canvas.width, 800);
  assert.equal(host.pending(), 0);
  size = { width: 1024, height: 768, scaleMilli: 1000 };
  const frame = host.drainFrame(5);
  assert.deepEqual(frame.events, []);
  assert.equal(canvas.height, 768);
  assert.equal(await host.execute({ type: "SetCursor", cursor: "Text" }), true);
  assert.deepEqual(sent, [{ type: "SetCursor", cursor: "Text" }]);
  assert.equal(canvas.style.cursor, undefined, "the worker does not touch the DOM");
  // The page side: no storage leg, a transferred canvas it must
  // not resize, and a callback when an event queues.
  const page = makeHost({
    canvas: new FakeCanvas(),
    options: {
      storage: null,
      applySize: (s) => sizes.push(s),
      onQueued: () => queued.push(1),
    },
  });
  assert.equal(page.canvas.width, 300, "applySize owns the backing store");
  assert.equal(sizes.length >= 1, true);
  assert.equal(page.host.storage, null);
  assert.equal(await page.host.execute({ type: "Storage", request: {} }), false);
  page.host.queue({ type: "Focus", focused: true });
  assert.equal(queued.length >= 1, true);
});

test("the module instantiates with the default storage import and with a server", async () => {
  const host = await loadHost(await readFile(wasmPath));
  host.destroy();
  const seen = [];
  const served = await loadHost(await readFile(wasmPath), {
    storage: { read_range: (handle, offset, ptr, len) => { seen.push([handle, offset, ptr, len]); return 0; } },
  });
  served.destroy();
  assert.deepEqual(seen, []);
});

test("browser shortcuts work only while the mouse is free", () => {
  const { host, canvas, doc, win } = makeHost();
  host.drainFrame(1000);
  const taken = (code, key, ctrlKey = false) =>
    win.dispatch("keydown", { code, key, ctrlKey }).defaultPrevented;
  const chords = () => [
    taken("KeyR", "r", true), taken("F5", "F5"), taken("F11", "F11"),
  ];
  assert.deepEqual(chords(), [false, false, false]);
  assert.equal(taken("Tab", "Tab"), true);
  doc.pointerLockElement = canvas;
  doc.dispatch("pointerlockchange", {});
  assert.deepEqual(chords(), [true, true, true]);
  host.detach();
});
