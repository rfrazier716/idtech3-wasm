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

import { audioLatencySeconds, createMumbleOffer } from "./host.js";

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
    storage: { persist: async () => true },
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
      // Other legs refuse rather than pretend.
      { type: "Storage", request: { id: 1 } },
      { type: "Random", id: 2, len: 16 },
    ]),
    [true, true, true, true, false, false],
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
