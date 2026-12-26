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
