import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import {
  createCapture, crc32, zipStored,
  CAPTURE_CONSOLE_RING, CAPTURE_INPUT_RING,
} from "./capture.js";
import { createJankMonitor } from "./jank.js";

function parseZip(bytes) {
  const view = new DataView(bytes.buffer, bytes.byteOffset,
    bytes.byteLength);
  const entries = new Map();
  let at = 0;
  while (view.getUint32(at, true) === 0x04034b50) {
    const crc = view.getUint32(at + 14, true);
    const size = view.getUint32(at + 18, true);
    const nameLen = view.getUint16(at + 26, true);
    const extraLen = view.getUint16(at + 28, true);
    const name = new TextDecoder().decode(
      bytes.subarray(at + 30, at + 30 + nameLen));
    const data = bytes.subarray(at + 30 + nameLen + extraLen,
      at + 30 + nameLen + extraLen + size);
    assert.equal(crc32(data), crc, `CRC mismatch for ${name}`);
    entries.set(name, data);
    at += 30 + nameLen + extraLen + size;
  }
  assert.equal(view.getUint32(at, true), 0x02014b50, "central directory");
  return entries;
}
const text = (entries, name) =>
  new TextDecoder().decode(entries.get(name));

function fakeCapture(overrides = {}) {
  let t = 0;
  const downloads = [];
  let prompts = 0;
  const capture = createCapture({
    now: () => t,
    wallNow: () => 1767225600000,
    screenshot: async () => new Uint8Array([137, 80, 78, 71]),
    facts: () => ({ userAgent: "test" }),
    download: (filename, bytes) => downloads.push({ filename, bytes }),
    promptNote: () => { prompts++; return "felt wrong"; },
    ...overrides,
  });
  return { capture, downloads, advance: (ms) => { t += ms; },
    prompts: () => prompts };
}

test("crc32 matches the standard check value", () => {
  assert.equal(crc32(new TextEncoder().encode("123456789")), 0xcbf43926);
});

test("zipStored round-trips through a parser and unzip", () => {
  const bytes = zipStored([
    { name: "a.txt", data: "hello" },
    { name: "dir/b.bin", data: new Uint8Array([0, 1, 2, 255]) },
  ]);
  const entries = parseZip(bytes);
  assert.equal(text(entries, "a.txt"), "hello");
  assert.deepEqual([...entries.get("dir/b.bin")], [0, 1, 2, 255]);
  const dir = mkdtempSync(join(tmpdir(), "capture-zip-"));
  const path = join(dir, "bundle.zip");
  writeFileSync(path, bytes);
  const listing = execFileSync("unzip", ["-t", path],
    { encoding: "utf8" });
  assert.match(listing, /No errors detected/);
});

test("rings are bounded and wrap oldest-first", async () => {
  const { capture } = fakeCapture();
  for (let i = 0; i < CAPTURE_CONSOLE_RING + 5; i++) {
    capture.recordConsole(`line ${i}`, i);
  }
  for (let i = 0; i < CAPTURE_INPUT_RING + 3; i++) {
    capture.recordInput(i, [{ type: "Key", key: i }]);
  }
  const stats = capture.stats();
  assert.equal(stats.consoleLines, CAPTURE_CONSOLE_RING);
  assert.equal(stats.inputEvents, CAPTURE_INPUT_RING);
  const bundle = await capture.trigger("api");
  const entries = parseZip(bundle.bytes);
  const lines = text(entries, "console.log").trim().split("\n");
  assert.match(lines[0], /line 5$/);
  assert.match(lines.at(-1), new RegExp(`line ${CAPTURE_CONSOLE_RING + 4}$`));
  const input = JSON.parse(text(entries, "input.json"));
  assert.equal(input[0].event.key, 3);
  assert.equal(input.length, CAPTURE_INPUT_RING);
});

test("trigger bundle carries reason, facts, note, screenshot", async () => {
  const { capture, downloads, prompts } = fakeCapture();
  capture.recordConsole("boot ok", 1);
  capture.recordInput(2, [{ type: "Key", key: 13, down: true }]);
  const bundle = await capture.trigger("api", "from automation");
  const entries = parseZip(bundle.bytes);
  const manifest = JSON.parse(text(entries, "manifest.json"));
  assert.equal(manifest.reason, "api");
  assert.equal(manifest.note, "from automation");
  assert.equal(manifest.facts.userAgent, "test");
  assert.equal(manifest.counts.consoleLines, 1);
  assert.ok(manifest.gaps.length >= 2);
  assert.equal(text(entries, "note.txt"), "from automation\n");
  assert.deepEqual([...entries.get("screenshot.png")], [137, 80, 78, 71]);
  assert.equal(prompts(), 0, "api trigger never prompts");
  assert.equal(downloads.length, 0, "api trigger does not download");
  assert.equal(capture.lastBundle(), bundle);
  assert.match(bundle.filename, /^rageshake-.*-api\.zip$/);
});

test("human trigger prompts after freeze and downloads", async () => {
  const { capture, downloads, prompts } = fakeCapture();
  const bundle = await capture.trigger("enter-x5");
  assert.equal(prompts(), 1);
  assert.equal(bundle.note, "felt wrong");
  assert.equal(downloads.length, 1);
  assert.equal(downloads[0].filename, bundle.filename);
});

function fakeTarget() {
  const handlers = new Set();
  return {
    ownerDocument: { activeElement: null },
    addEventListener: (type, fn) => handlers.add(fn),
    removeEventListener: (type, fn) => handlers.delete(fn),
    key: (event) => { for (const fn of handlers) fn(event); },
  };
}
const enter = (extra = {}) => ({ key: "Enter", code: "Enter",
  target: { tagName: "CANVAS" }, ...extra });

test("enter five times in the window triggers, guards hold", async () => {
  const { capture, advance, downloads } = fakeCapture();
  const target = fakeTarget();
  const detach = capture.attachEnterTrigger(target);
  // Four presses, a repeat, a text-entry press, other keys:
  // none of the guarded presses count.
  for (let i = 0; i < 4; i++) { target.key(enter()); advance(100); }
  target.key(enter({ repeat: true }));
  target.key(enter({ target: { tagName: "INPUT" } }));
  target.key(enter({ isComposing: true }));
  target.key({ key: "a", code: "KeyA", target: { tagName: "CANVAS" } });
  assert.equal(downloads.length, 0);
  target.key(enter());
  await capture.trigger("api"); // joins the in-flight human capture
  assert.equal(downloads.length, 1);
  assert.equal(capture.lastBundle().reason, "enter-x5");
  // Presses older than the window fall out.
  for (let i = 0; i < 4; i++) { target.key(enter()); advance(100); }
  advance(2500);
  target.key(enter());
  assert.equal(downloads.length, 1);
  detach();
  for (let i = 0; i < 5; i++) target.key(enter());
  assert.equal(downloads.length, 1);
});

test("auto-jank dumps on episodes, cooldown rate-limits", async () => {
  let t = 0;
  const jank = createJankMonitor({ now: () => t, warmupFrames: 2 });
  const { capture, downloads } = fakeCapture({ jank, now: () => t });
  const frame = (interval, workMs) => {
    jank.beginFrame(t, 0);
    t += workMs;
    jank.markPhase("step");
    jank.endFrame();
    t += interval - workMs;
  };
  for (let i = 0; i < 90; i++) frame(16.7, 2);
  frame(80, 70); frame(16.7, 2); // jank episode, auto off
  assert.equal(capture.stats().bundles, 0);
  capture.setAutoJank({ enabled: true, cooldownMs: 5000 });
  frame(80, 70); frame(16.7, 2); // episode -> bundle
  await capture.trigger("api");
  assert.equal(capture.stats().bundles, 1);
  assert.equal(capture.lastBundle().reason, "jank-auto");
  assert.ok(capture.lastBundle().manifest.jankEvent);
  frame(80, 70); frame(16.7, 2); // inside cooldown
  assert.equal(capture.stats().bundles, 1);
  t += 6000;
  frame(80, 70); frame(16.7, 2); // cooldown over -> bundle
  await capture.trigger("api");
  assert.equal(capture.stats().bundles, 2);
  assert.equal(downloads.length, 0, "auto path pulls bytes, no download");
});

test("auto-jank enforces maxPerMinute sliding window, invokes onAutoBundle and extraEntries", async () => {
  let t = 0;
  const autoSeen = [];
  const jank = createJankMonitor({ now: () => t, warmupFrames: 2 });
  const { capture, downloads } = fakeCapture({
    jank,
    now: () => t,
    onAutoBundle: (bundle) => autoSeen.push(bundle),
    extraEntries: () => [{ name: "engine.jsonl", data: "{\"frame\":1}\n" }],
  });
  const frame = (interval, workMs) => {
    jank.beginFrame(t, 0);
    t += workMs;
    jank.markPhase("step");
    jank.endFrame();
    t += interval - workMs;
  };
  capture.setAutoJank({ enabled: true, cooldownMs: 1000, maxPerMinute: 3 });
  for (let i = 0; i < 90; i++) frame(16.7, 2);
  // 4 episodes spaced 5 s apart: only first 3 fit in the 60 s window.
  for (let i = 0; i < 4; i++) {
    frame(80, 70); frame(16.7, 2);
    await new Promise((resolve) => setImmediate(resolve));
    t += 5000;
  }
  assert.equal(capture.stats().bundles, 3);
  assert.equal(autoSeen.length, 3);
  assert.equal(downloads.length, 0);
  const entries = parseZip(autoSeen[0].bytes);
  assert.equal(text(entries, "engine.jsonl"), "{\"frame\":1}\n");
  // Advance past the first dump's 60 s window: 4th dump is allowed.
  t += 45000;
  frame(80, 70); frame(16.7, 2);
  await new Promise((resolve) => setImmediate(resolve));
  assert.equal(capture.stats().bundles, 4);
  assert.equal(autoSeen.length, 4);
});
