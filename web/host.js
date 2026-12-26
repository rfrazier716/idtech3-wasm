// Hand-written shell for the raw wasm32-unknown-unknown product
// module (Emscripten removal E1). No wasm-bindgen, no generated
// glue, no dependencies: the module imports a small grouped
// table and exports a small versioned surface, and this file
// is the whole bridge.
//
// Import groups are wasm import modules, named for growth:
//   log:    write(ptr, len)        UTF-8 bytes in module memory
//   clock:  now_ms() -> u32        monotonic milliseconds
//   random: fill(ptr, len)         fill module memory with entropy
// The E1 module imports nothing yet; defaults below are the
// real browser behaviors later milestones will call, and an
// embedder overrides any group member by passing its own.
//
// Buffer ownership is explicit: alloc returns a pointer the
// caller writes into and later frees at the same size and
// align. Memory growth detaches old ArrayBuffers, so read
// api.memory.buffer fresh after any call that may allocate.
//
// Host state is handle-based: loadHost creates one handle,
// the api methods close over it, and api.destroy() releases
// it. Two loadHost instances are fully independent.

const ABI_VERSION = 1;

async function sourceBytes(source) {
  if (source instanceof Uint8Array) {
    return source;
  }
  if (source instanceof ArrayBuffer) {
    return new Uint8Array(source);
  }
  // URL or URL string: fetch it. Assets and the module itself
  // arrive the same way; nothing is bundled into the shell.
  const response = await fetch(source);
  if (!response.ok) {
    throw new Error(`loadHost: fetch ${source} failed: ${response.status}`);
  }
  return new Uint8Array(await response.arrayBuffer());
}

/// Instantiate the host module from a URL or bytes, check the
/// ABI version, and return the wrapped export surface.
/// `imports` overrides members of the grouped import table:
/// { log: { write }, clock: { now_ms }, random: { fill } }.
export async function loadHost(source, imports = {}) {
  let instance = null;
  const memoryBytes = (ptr, len) =>
    new Uint8Array(instance.exports.memory.buffer, ptr, len);

  const defaults = {
    log: {
      write(ptr, len) {
        console.log(new TextDecoder().decode(memoryBytes(ptr, len)));
      },
    },
    clock: {
      now_ms() {
        return Math.floor(performance.now()) >>> 0;
      },
    },
    random: {
      fill(ptr, len) {
        crypto.getRandomValues(memoryBytes(ptr, len));
      },
    },
  };

  const importObject = {};
  for (const group of Object.keys(defaults)) {
    importObject[group] = { ...defaults[group], ...imports[group] };
  }
  // Groups the shell does not know yet pass through untouched,
  // so a newer module against an older shell fails at
  // instantiation with the missing name, not silently.
  for (const group of Object.keys(imports)) {
    if (!(group in importObject)) {
      importObject[group] = imports[group];
    }
  }

  const bytes = await sourceBytes(source);
  ({ instance } = await WebAssembly.instantiate(bytes, importObject));
  const exports = instance.exports;

  const abiVersion = exports.idt3_abi_version();
  if (abiVersion !== ABI_VERSION) {
    throw new Error(
      `loadHost: ABI version ${abiVersion}, shell expects ${ABI_VERSION}`,
    );
  }

  let handle = exports.idt3_create();
  if (handle === 0) {
    throw new Error("loadHost: idt3_create returned null");
  }

  return {
    abiVersion,
    /// The module memory. Its buffer detaches on growth; take
    /// fresh views after allocating calls.
    memory: exports.memory,

    /// Allocate size bytes at align for the shell to write
    /// into. Throws on refusal; pair with free at the same
    /// size and align.
    alloc(size, align = 8) {
      const ptr = exports.idt3_alloc(size, align);
      if (ptr === 0) {
        throw new Error(`loadHost: alloc(${size}, ${align}) refused`);
      }
      return ptr;
    },

    free(ptr, size, align = 8) {
      exports.idt3_free(ptr, size, align);
    },

    /// Queue one keyboard transition. key is an engine key
    /// number; down and repeat are booleans.
    queueKey(key, down, repeat, timeMs) {
      exports.idt3_queue_key(
        handle,
        key,
        down ? 1 : 0,
        repeat ? 1 : 0,
        timeMs >>> 0,
      );
    },

    /// Drain the queue as one frame; returns the event count.
    drainFrame(nowMs) {
      return exports.idt3_drain_frame(handle, nowMs >>> 0);
    },

    /// Events dropped to queue overflow since create.
    dropped() {
      return exports.idt3_dropped(handle);
    },

    /// Release the host state handle. Idempotent: the handle
    /// becomes null, and the stateful methods above degrade
    /// to the module's null-handle behavior (queue no-op,
    /// drain and dropped return 0).
    destroy() {
      exports.idt3_destroy(handle);
      handle = 0;
    },
  };
}

// E4.5 audio host values beside the SDL device legs.
// Output is an AudioWorklet ring the engine submits
// interleaved float frames into; capture is a
// permission-gated getUserMedia stream whose arrivals
// queue as step inputs. Latency measurement method:
// granted shape reports baseLatency plus outputLatency
// from the AudioContext, and the worklet reports queued
// frames each submit, so total output latency is
// (queuedFrames / sampleRate) + base + output. Underruns
// count worklet quanta that ran dry. No budget is set
// here; Ryan sets it at flip with measured numbers.
export function audioLatencySeconds({ queuedFrames, sampleRate, baseLatency = 0, outputLatency = 0 }) {
  if (!sampleRate) return null;
  return queuedFrames / sampleRate + baseLatency + outputLatency;
}

export async function openAudioOutput({ sampleRate = 48000, channels = 2, context } = {}) {
  const ctx = context ?? new AudioContext({ sampleRate, latencyHint: "interactive" });
  const workletSource = `
    class Idt3Output extends AudioWorkletProcessor {
      constructor() { super(); this.queue = []; this.queued = 0; this.underruns = 0;
        this.port.onmessage = (e) => { this.queue.push(e.data); this.queued += e.data.length; }; }
      process(inputs, outputs) {
        const out = outputs[0]; const frames = out[0].length; const ch = out.length;
        let done = 0;
        while (done < frames && this.queue.length) {
          const buf = this.queue[0]; const avail = buf.length / ch;
          const take = Math.min(avail, frames - done);
          for (let c = 0; c < ch; c++)
            for (let i = 0; i < take; i++) out[c][done + i] = buf[i * ch + c];
          if (take === avail) this.queue.shift();
          else this.queue[0] = buf.subarray(take * ch);
          this.queued -= take * ch; done += take;
        }
        if (done < frames) { this.underruns++; for (let c = 0; c < ch; c++) out[c].fill(0, done); }
        this.port.postMessage({ queuedFrames: this.queued / ch, underruns: this.underruns });
        return true;
      }
    }
    registerProcessor("idt3-output", Idt3Output);`;
  const url = URL.createObjectURL(new Blob([workletSource], { type: "text/javascript" }));
  await ctx.audioWorklet.addModule(url);
  const node = new AudioWorkletNode(ctx, "idt3-output", { outputChannelCount: [channels] });
  node.connect(ctx.destination);
  let stats = { queuedFrames: 0, underruns: 0 };
  node.port.onmessage = (e) => { stats = e.data; };
  return {
    sampleRate: ctx.sampleRate,
    channels,
    submit(interleavedFloat32) { node.port.postMessage(interleavedFloat32); },
    latencySeconds() {
      return audioLatencySeconds({
        queuedFrames: stats.queuedFrames,
        sampleRate: ctx.sampleRate,
        baseLatency: ctx.baseLatency ?? 0,
        outputLatency: ctx.outputLatency ?? 0,
      });
    },
    underruns() { return stats.underruns; },
    async close() { node.disconnect(); await ctx.close(); },
  };
}

// Capture arrivals queue as values; the engine drains
// them as step inputs, never through a callback into a
// live engine frame.
export async function openAudioCapture({ onArrival } = {}) {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { echoCancellation: true, noiseSuppression: true, channelCount: 1 },
  });
  const ctx = new AudioContext({ sampleRate: 48000 });
  const source = ctx.createMediaStreamSource(stream);
  const arrivals = [];
  const workletSource = `
    class Idt3Capture extends AudioWorkletProcessor {
      process(inputs) { const ch = inputs[0][0];
        if (ch) this.port.postMessage(ch.slice());
        return true; }
    }
    registerProcessor("idt3-capture", Idt3Capture);`;
  const url = URL.createObjectURL(new Blob([workletSource], { type: "text/javascript" }));
  await ctx.audioWorklet.addModule(url);
  const node = new AudioWorkletNode(ctx, "idt3-capture");
  node.port.onmessage = (e) => {
    const arrival = { samples: e.data, sampleRate: ctx.sampleRate };
    arrivals.push(arrival);
    onArrival?.(arrival);
  };
  source.connect(node);
  return {
    drain() { return arrivals.splice(0); },
    async close() {
      source.disconnect(); node.disconnect();
      for (const track of stream.getTracks()) track.stop();
      await ctx.close();
    },
  };
}

// Mumble host values offer: embedder receives position,
// front, top values; off unless a listener registers.
export function createMumbleOffer() {
  let listener = null;
  let latest = null;
  return {
    onValues(fn) { listener = fn; },
    offer(values) { latest = values; listener?.(values); },
    latest() { return latest; },
    suppressesVoipCapture() { return listener !== null; },
  };
}
