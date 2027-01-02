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
//   storage: read_range(handle, offset, dst_ptr, len) -> i32
//            the one synchronous storage call: bytes of an
//            open pack into module memory (see executor
//            readRange below). The default knows no pack.
// Defaults below are the real browser behaviors, and an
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
    storage: {
      // No pack is open until an embedder serves handles
      // (the engine worker does): -1, bad handle.
      read_range() { return -1; },
    },
  };

  // GL imports forward to a late-bound table: the module
  // imports gl.* at instantiation, but the real table
  // (createGlImportModule) needs the instance memory.
  // Embedders call api.setGlImports(browserHost.glImports(api.memory))
  // after load; until then calls are counted no-ops
  // returning 0, which the renderer reads as no context.
  let glTable = imports.gl ?? null;
  let glStubCalls = 0;
  const glForward = {};
  for (const name of GL_IMPORT_NAMES) {
    glForward[name] = (...args) => {
      if (glTable?.[name]) return glTable[name](...args);
      glStubCalls++;
      return 0;
    };
  }
  defaults.gl = glForward;

  const importObject = {};
  for (const group of Object.keys(defaults)) {
    importObject[group] = group === "gl"
      ? glForward
      : { ...defaults[group], ...imports[group] };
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

    /// Raw entry step: first call settles init legs, later
    /// calls drain queued input and settle one engine step.
    /// Returns settled leg count.
    stepEngine(nowMs) {
      return exports.idt3_engine_step(handle, nowMs >>> 0);
    },
    engineRequests() {
      return exports.idt3_engine_requests(handle);
    },
    engineRest() {
      return exports.idt3_engine_rest(handle);
    },

    /// Bind the real GL import table (see glForward above).
    setGlImports(table) { glTable = table; },
    glStubCalls() { return glStubCalls; },

    /// Queue one whole FrameInput (drainFrame shape) and
    /// settle one composed step. Throws on wire refusal.
    queueFrame(frame) {
      const bytes = encodeFrameInput(frame);
      const ptr = this.alloc(bytes.length, 8);
      try {
        new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes);
        const settled = exports.idt3_queue_frame(handle, ptr, bytes.length);
        if (settled === 0xffffffff) {
          throw new Error("queueFrame: wire decode refused");
        }
        return settled;
      } finally {
        this.free(ptr, bytes.length, 8);
      }
    },

    /// Take pending host requests as execute-shaped values.
    takeRequests() {
      const len = exports.idt3_take_requests(handle);
      const ptr = exports.idt3_requests_ptr(handle);
      if (!len || !ptr) return [];
      const bytes = new Uint8Array(exports.memory.buffer, ptr, len).slice();
      return decodeHostRequests(bytes);
    },

    /// Debug build only: read-only composition state as a
    /// parsed object (steps, menu, client state, map, snapshot,
    /// player). The product module has no probe export; this
    /// returns null there.
    probe() {
      if (!exports.idt3_probe) return null;
      const len = exports.idt3_probe(handle);
      const ptr = exports.idt3_probe_ptr(handle);
      if (!len || !ptr) return null;
      const bytes = new Uint8Array(exports.memory.buffer, ptr, len).slice();
      return JSON.parse(new TextDecoder().decode(bytes));
    },

    /// Queue one console command line for the next step.
    queueCommand(text) {
      const bytes = new TextEncoder().encode(text);
      const ptr = this.alloc(bytes.length || 1, 8);
      try {
        new Uint8Array(exports.memory.buffer, ptr, bytes.length).set(bytes);
        exports.idt3_queue_command(handle, ptr, bytes.length);
      } finally { this.free(ptr, bytes.length || 1, 8); }
    },

    /// Report DMA position in samples (dmaPosition shape).
    noteDma(dmaPosSamples) {
      exports.idt3_note_dma(handle, dmaPosSamples | 0);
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

// A browser that blocks autoplay opens the context suspended
// and leaves it so until a user gesture resumes it.
function resumeOnGesture(ctx, target = globalThis) {
  const gestures = ["pointerdown", "keydown"];
  const resume = () => {
    if (ctx.state === "suspended") void ctx.resume().catch(() => {});
    if (ctx.state !== "suspended") {
      for (const type of gestures) target.removeEventListener?.(type, resume, true);
    }
  };
  for (const type of gestures) target.addEventListener?.(type, resume, true);
}

// The output ring is the engine's DMA buffer (DMA_RING_FRAMES
// in host-web). The mixer repaints ahead of the play position
// each frame, so a submission overwrites the ring where it says:
// appending it to a queue would play the overlaps twice and fall
// further behind every frame. The play position follows the
// device clock whether or not anything was written.
export const AUDIO_RING_FRAMES = 16384;

export class OutputRing {
  constructor(ringFrames, channels) {
    this.ring = ringFrames;
    this.channels = channels;
    this.data = new Float32Array(ringFrames * channels);
    this.played = 0;
    this.ahead = 0;
    this.underruns = 0;
    this.started = false;
  }
  write(ringFrame, samples) {
    const read = this.played % this.ring;
    const frames = samples.length / this.channels;
    for (let i = 0; i < frames; i++) {
      const at = (ringFrame + i) % this.ring;
      const offset = (at - read + this.ring) % this.ring;
      // The last quarter is behind the play position: too late.
      if (offset >= this.ring * 0.75) continue;
      for (let c = 0; c < this.channels; c++) {
        this.data[at * this.channels + c] = samples[i * this.channels + c];
      }
      if (offset >= this.ahead) this.ahead = offset + 1;
      this.started = true;
    }
  }
  read(out) {
    const frames = out[0].length;
    for (let i = 0; i < frames; i++) {
      const at = ((this.played + i) % this.ring) * this.channels;
      for (let c = 0; c < this.channels; c++) {
        out[c][i] = this.data[at + c];
        this.data[at + c] = 0;
      }
    }
    this.played += frames;
    if (this.started && this.ahead < frames) this.underruns++;
    this.ahead = Math.max(0, this.ahead - frames);
  }
}

export async function openAudioOutput({ sampleRate = 48000, channels = 2, context } = {}) {
  const ctx = context ?? new AudioContext({ sampleRate, latencyHint: "interactive" });
  const workletSource = `
    ${OutputRing.toString()}
    class Idt3Output extends AudioWorkletProcessor {
      constructor() { super(); this.ring = new OutputRing(${AUDIO_RING_FRAMES}, ${channels});
        this.port.onmessage = (e) => this.ring.write(e.data.ringFrame, e.data.samples); }
      process(inputs, outputs) {
        this.ring.read(outputs[0]);
        this.port.postMessage({ queuedFrames: this.ring.ahead, underruns: this.ring.underruns,
          playedFrames: this.ring.played });
        return true;
      }
    }
    registerProcessor("idt3-output", Idt3Output);`;
  const url = URL.createObjectURL(new Blob([workletSource], { type: "text/javascript" }));
  await ctx.audioWorklet.addModule(url);
  if (!context) resumeOnGesture(ctx);
  const node = new AudioWorkletNode(ctx, "idt3-output", { outputChannelCount: [channels] });
  node.connect(ctx.destination);
  let stats = { queuedFrames: 0, underruns: 0, playedFrames: 0 };
  node.port.onmessage = (e) => { stats = e.data; };
  return {
    sampleRate: ctx.sampleRate,
    channels,
    submit(samples, ringFrame) { node.port.postMessage({ ringFrame, samples }); },
    latencySeconds() {
      return audioLatencySeconds({
        queuedFrames: stats.queuedFrames,
        sampleRate: ctx.sampleRate,
        baseLatency: ctx.baseLatency ?? 0,
        outputLatency: ctx.outputLatency ?? 0,
      });
    },
    underruns() { return stats.underruns; },
    playedFrames() { return stats.playedFrames ?? 0; },
    dmaPosition(ringFrames = AUDIO_RING_FRAMES) { return dmaPosition({ playedFrames: stats.playedFrames ?? 0, ringFrames, channels }); },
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

// Host-entry legs for the raw product. These shapes settle
// live in the shipped shell and are tested against fakes so
// entry changes do not change behavior.

// DMA position shape: the mixer clock takes dma_pos in
// samples (frames times channels) inside the ring, exactly
// SNDDMA_GetDMAPos. The worklet reports played frames; the
// host folds them into the ring the engine painted.
export function dmaPosition({ playedFrames = 0, ringFrames, channels = 2 } = {}) {
  if (!ringFrames || ringFrames <= 0) return { frame: 0, dmaPos: 0, wraps: 0 };
  const played = Math.max(0, Math.floor(playedFrames));
  const frame = played % ringFrames;
  return { frame, dmaPos: frame * channels, wraps: Math.floor(played / ringFrames) };
}

// Gamma postprocess values, mirroring render::gamma_postprocess:
// exponent 1/gamma with gamma clamped 0.5..3, disabled at
// neutral gamma and intensity.
export function gammaPostprocessValues(gamma, intensity = 1) {
  const clamped = Math.min(3, Math.max(0.5, gamma));
  return {
    exponent: 1 / clamped,
    intensity,
    enabled: Math.abs(clamped - 1) > Number.EPSILON || Math.abs(intensity - 1) > Number.EPSILON,
  };
}

// Gamma final pass: WebGL has no gamma ramp, so the flip
// renders the scene to a texture and this pass applies
// pow(color, exponent) * intensity to the default
// framebuffer, replacing sdl_gamma.c. Neutral values skip
// the draw entirely; the caller presents the scene as-is.
export function createGammaFinalPass(gl) {
  let program = null;
  let vao = null;
  function ensure() {
    if (program) return true;
    if (!gl?.createShader) return false;
    const vs = gl.createShader(gl.VERTEX_SHADER);
    gl.shaderSource(vs, "#version 300 es\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);gl_Position=vec4(p*2.0-1.0,0.0,1.0);}");
    gl.compileShader(vs);
    const fs = gl.createShader(gl.FRAGMENT_SHADER);
    gl.shaderSource(fs, "#version 300 es\nprecision highp float;uniform sampler2D uTex;uniform float uExponent;uniform float uIntensity;uniform vec2 uSize;out vec4 o;void main(){vec4 c=texelFetch(uTex,ivec2(gl_FragCoord.xy),0);o=vec4(pow(c.rgb,vec3(uExponent))*uIntensity,c.a);}");
    gl.compileShader(fs);
    program = gl.createProgram();
    gl.attachShader(program, vs);
    gl.attachShader(program, fs);
    gl.linkProgram(program);
    vao = gl.createVertexArray ? gl.createVertexArray() : null;
    return true;
  }
  return {
    apply(texture, width, height, gamma, intensity = 1) {
      const values = gammaPostprocessValues(gamma, intensity);
      if (!values.enabled) return { applied: false, values };
      if (!ensure()) return { applied: false, values };
      gl.bindFramebuffer?.(gl.FRAMEBUFFER ?? 0x8d40, null);
      gl.viewport(0, 0, width, height);
      gl.useProgram(program);
      if (vao && gl.bindVertexArray) gl.bindVertexArray(vao);
      gl.activeTexture(gl.TEXTURE0 ?? 0x84c0);
      gl.bindTexture(gl.TEXTURE_2D ?? 0x0de1, texture);
      const loc = (name) => gl.getUniformLocation(program, name);
      gl.uniform1i(loc("uTex"), 0);
      gl.uniform1f(loc("uExponent"), values.exponent);
      gl.uniform1f(loc("uIntensity"), values.intensity);
      if (gl.uniform2f) gl.uniform2f(loc("uSize"), width, height);
      gl.drawArrays(gl.TRIANGLES ?? 4, 0, 3);
      return { applied: true, values };
    },
  };
}

// GL import module: the 56 gl.* names in
// rust/host-imports-target.txt, C-shaped (integer handles,
// pointers into module memory) over a WebGL2 context.
// Handles are table indices; 0 is null, as C. Memory views
// are taken fresh per call because growth detaches buffers.
// Swap is not a GL import: Present ends the step and the
// browser composites, which is the flip replacement for
// SDL_GL_SwapWindow.
export const GL_IMPORT_NAMES = [
  "glActiveTexture","glAttachShader","glBindAttribLocation","glBindBuffer",
  "glBindTexture","glBindVertexArray","glBlendFunc","glBufferData",
  "glClear","glClearColor","glClearDepthf","glCompileShader",
  "glCreateProgram","glCreateShader","glCullFace","glDeleteBuffers",
  "glDeleteProgram","glDeleteShader","glDeleteTextures","glDeleteVertexArrays",
  "glDepthFunc","glDepthMask","glDepthRangef","glDetachShader","glDisable",
  "glDrawElements","glEnable","glEnableVertexAttribArray","glFinish",
  "glGenBuffers","glGenTextures","glGenVertexArrays","glGetError",
  "glGetIntegerv","glGetProgramiv","glGetShaderiv","glGetUniformLocation",
  "glLinkProgram","glPixelStorei","glPolygonOffset","glReadPixels","glScissor",
  "glShaderSource","glTexImage2D","glTexParameterf","glTexParameteri",
  "glTexSubImage2D","glUniform1f","glUniform1i","glUniform3f","glUniform4f",
  "glUniformMatrix4fv","glUseProgram","glVertexAttribPointer","glViewport",
];

export function createGlImportModule({ gl, getGl, memory } = {}) {
  const ctx = () => (getGl ? getGl() : gl);
  const tables = { program: [null], shader: [null], buffer: [null], texture: [null], vao: [null], uniform: [null] };
  const free = { program: [], shader: [], buffer: [], texture: [], vao: [], uniform: [] };
  const uniformIds = new Map();
  const decoder = new TextDecoder();
  const alloc = (table, obj) => {
    if (obj == null) return 0;
    const slot = free[table].length ? free[table].pop() : tables[table].length;
    tables[table][slot] = obj;
    return slot;
  };
  const internUniform = (obj) => {
    if (obj == null) return -1;
    const existing = uniformIds.get(obj);
    if (existing !== undefined) return existing;
    const id = alloc("uniform", obj);
    uniformIds.set(obj, id);
    return id;
  };
  const lookup = (table, id) => (id > 0 ? tables[table][id] ?? null : null);
  const drop = (table, id) => {
    if (id > 0 && tables[table][id] != null) {
      tables[table][id] = null;
      free[table].push(id);
    }
  };
  const bytes = (ptr, len) => new Uint8Array(memory.buffer, ptr, len);
  const i32s = (ptr, n) => new Int32Array(memory.buffer, ptr, n);
  const u32s = (ptr, n) => new Uint32Array(memory.buffer, ptr, n);
  const f32s = (ptr, n) => new Float32Array(memory.buffer, ptr, n);
  // WebGL2 reads synchronously from views over a non-shared ArrayBuffer;
  // only copy when backed by a SharedArrayBuffer (which WebGL rejects).
  const isShared = () =>
    typeof SharedArrayBuffer === "function" && memory.buffer instanceof SharedArrayBuffer;
  const bytesView = (ptr, len) => {
    const view = bytes(ptr, len);
    return isShared() ? view.slice() : view;
  };
  const f32View = (ptr, n) => {
    const view = f32s(ptr, n);
    return isShared() ? view.slice() : view;
  };
  const cstring = (ptr) => {
    const view = new Uint8Array(memory.buffer);
    let end = ptr;
    while (view[end] !== 0) end++;
    return decoder.decode(view.subarray(ptr, end));
  };
  // The bytes GL reads for an image of unsigned bytes: the
  // renderer uploads RGB as well as RGBA, and rows start on the
  // unpack alignment.
  let unpackAlignment = 4;
  const image = (ptr, w, h, format) => {
    const row = w * (format === 0x1907 /* RGB */ ? 3 : 4);
    const stride = Math.ceil(row / unpackAlignment) * unpackAlignment;
    return bytesView(ptr, w && h ? stride * (h - 1) + row : 0);
  };
  const gen = (table, make) => (n, ptr) => {
    const out = u32s(ptr, n);
    for (let i = 0; i < n; i++) out[i] = alloc(table, make());
  };
  const del = (table, remove) => (n, ptr) => {
    const ids = [...u32s(ptr, n)];
    for (const id of ids) { const obj = lookup(table, id); if (obj) remove(obj); drop(table, id); }
  };
  const mod = {
    glActiveTexture: (t) => ctx().activeTexture(t),
    glAttachShader: (p, s) => ctx().attachShader(lookup("program", p), lookup("shader", s)),
    glBindAttribLocation: (p, i, name) => ctx().bindAttribLocation(lookup("program", p), i, cstring(name)),
    glBindBuffer: (t, b) => ctx().bindBuffer(t, lookup("buffer", b)),
    glBindTexture: (t, tex) => ctx().bindTexture(t, lookup("texture", tex)),
    glBindVertexArray: (a) => ctx().bindVertexArray(lookup("vao", a)),
    glBlendFunc: (a, b) => ctx().blendFunc(a, b),
    glBufferData: (t, size, ptr, usage) => ctx().bufferData(t, ptr ? bytesView(ptr, size) : size, usage),
    glClear: (m) => ctx().clear(m),
    glClearColor: (r, g, b, a) => ctx().clearColor(r, g, b, a),
    glClearDepthf: (d) => ctx().clearDepth(d),
    glCompileShader: (s) => ctx().compileShader(lookup("shader", s)),
    glCreateProgram: () => alloc("program", ctx().createProgram()),
    glCreateShader: (kind) => alloc("shader", ctx().createShader(kind)),
    glCullFace: (m) => ctx().cullFace(m),
    glDeleteBuffers: del("buffer", (o) => ctx().deleteBuffer(o)),
    glDeleteProgram: (p) => { const o = lookup("program", p); if (o) ctx().deleteProgram(o); drop("program", p); },
    glDeleteShader: (s) => { const o = lookup("shader", s); if (o) ctx().deleteShader(o); drop("shader", s); },
    glDeleteTextures: del("texture", (o) => ctx().deleteTexture(o)),
    glDeleteVertexArrays: del("vao", (o) => ctx().deleteVertexArray(o)),
    glDepthFunc: (f) => ctx().depthFunc(f),
    glDepthMask: (f) => ctx().depthMask(Boolean(f)),
    glDepthRangef: (n, f) => ctx().depthRange(n, f),
    glDetachShader: (p, s) => ctx().detachShader(lookup("program", p), lookup("shader", s)),
    glDisable: (c) => ctx().disable(c),
    glDrawElements: (mode, count, kind, ptr) => ctx().drawElements(mode, count, kind, ptr),
    glEnable: (c) => ctx().enable(c),
    glEnableVertexAttribArray: (i) => ctx().enableVertexAttribArray(i),
    glFinish: () => ctx().finish(),
    glGenBuffers: gen("buffer", () => ctx().createBuffer()),
    glGenTextures: gen("texture", () => ctx().createTexture()),
    glGenVertexArrays: gen("vao", () => ctx().createVertexArray()),
    glGetError: () => ctx().getError(),
    glGetIntegerv: (pname, ptr) => { i32s(ptr, 1)[0] = ctx().getParameter(pname) ?? 0; },
    glGetProgramiv: (p, pname, ptr) => { i32s(ptr, 1)[0] = ctx().getProgramParameter(lookup("program", p), pname) ? 1 : 0; },
    glGetShaderiv: (s, pname, ptr) => { i32s(ptr, 1)[0] = ctx().getShaderParameter(lookup("shader", s), pname) ? 1 : 0; },
    glGetUniformLocation: (p, name) => internUniform(ctx().getUniformLocation(lookup("program", p), cstring(name))),
    glLinkProgram: (p) => ctx().linkProgram(lookup("program", p)),
    glPixelStorei: (p, v) => {
      if (p === 0x0cf5 /* UNPACK_ALIGNMENT */) unpackAlignment = v;
      ctx().pixelStorei(p, v);
    },
    glPolygonOffset: (f, u) => ctx().polygonOffset(f, u),
    glReadPixels: (x, y, w, h, format, kind, ptr) => ctx().readPixels(x, y, w, h, format, kind, bytes(ptr, w * h * 4)),
    glScissor: (x, y, w, h) => ctx().scissor(x, y, w, h),
    glShaderSource: (s, count, ptrs, lens) => {
      let source = "";
      const ptrArr = u32s(ptrs, count);
      for (let i = 0; i < count; i++) {
        if (lens) source += decoder.decode(bytes(ptrArr[i], i32s(lens, count)[i]));
        else source += cstring(ptrArr[i]);
      }
      ctx().shaderSource(lookup("shader", s), source);
    },
    glTexImage2D: (t, level, internal, w, h, border, format, kind, ptr) =>
      ctx().texImage2D(t, level, internal, w, h, border, format, kind, ptr ? image(ptr, w, h, format) : null),
    glTexParameterf: (t, p, v) => ctx().texParameterf(t, p, v),
    glTexParameteri: (t, p, v) => ctx().texParameteri(t, p, v),
    glTexSubImage2D: (t, level, x, y, w, h, format, kind, ptr) =>
      ctx().texSubImage2D(t, level, x, y, w, h, format, kind, image(ptr, w, h, format)),
    glUniform1f: (loc, v) => ctx().uniform1f(lookup("uniform", loc), v),
    glUniform1i: (loc, v) => ctx().uniform1i(lookup("uniform", loc), v),
    glUniform3f: (loc, a, b, c) => ctx().uniform3f(lookup("uniform", loc), a, b, c),
    glUniform4f: (loc, a, b, c, d) => ctx().uniform4f(lookup("uniform", loc), a, b, c, d),
    glUniformMatrix4fv: (loc, count, transpose, ptr) =>
      ctx().uniformMatrix4fv(lookup("uniform", loc), Boolean(transpose), f32View(ptr, count * 16)),
    glUseProgram: (p) => ctx().useProgram(lookup("program", p)),
    glVertexAttribPointer: (i, size, kind, norm, stride, ptr) =>
      ctx().vertexAttribPointer(i, size, kind, Boolean(norm), stride, ptr),
    glViewport: (x, y, w, h) => ctx().viewport(x, y, w, h),
  };
  return mod;
}


// E4.2 storage legs. Ryan verdict 2026-12-26: OPFS serves
// both storage classes. The contract interface is permanent
// surface, not seam debt: pack bytes are checksum-keyed cache
// (eviction acceptable), user state gets explicit flush and
// write-temp-rename atomicity, and a persist denial is a
// console capability fact. A native host later implements
// the same contract over a directory; the engine is unchanged.
// Demos are not retained in OPFS: recording streams into a
// download sink and completion hands the file to the browser
// download path. Playback reads a user-supplied file.
//
// Request shape mirrors contract StorageRequest:
// { id, kind, class, durability, path, bytes?, url?, checksum? }
// kind: Fetch Read Write Append Flush Delete List Quota ReleasePack
// checksum (optional, PackCache only) keys the file
// packs/<checksum>/<base>.
// class: PackCache UserState; durability: BestEffort Flush
// Completion: { id, result: { ok:true, value } |
//   { ok:false, error, ... } } with value one of
// { type:"Bytes", bytes } { type:"Names", names }
// { type:"Written", persisted } { type:"Quota", ... }
// { type:"Done" } { type:"Pack", handle, sizeBytes, persisted }.
// Progress: { id, receivedBytes, totalBytes }.
//
// Packs rest whole in storage and are never returned as bytes:
// Fetch of a PackCache file answers Pack, a handle the engine
// reads by range through executor.readRange (the module's
// storage.read_range import) until ReleasePack, which names
// the pack as the Fetch did. A download streams chunk by chunk
// into a temp file that is renamed over the target, so a pack
// in storage is whole or absent. Only a worker can open the
// OPFS sync access handles that make the reads synchronous.

export function packCacheKey(name, checksum) {
  const base = String(name).split("/").pop();
  return checksum ? `packs/${checksum}/${base}` : `packs/${base}`;
}

export function storagePathSegments(path) {
  const clean = String(path ?? "").replaceAll("\\", "/").replace(/^\/+/, "");
  if (!clean || clean.includes("::")) return null;
  const segments = clean.split("/").filter((part) => part && part !== ".");
  if (segments.some((part) => part === "..")) return null;
  return segments;
}

function bytewiseCompare(a, b) {
  const ea = new TextEncoder().encode(a);
  const eb = new TextEncoder().encode(b);
  for (let i = 0; i < Math.min(ea.length, eb.length); i++) {
    if (ea[i] !== eb[i]) return ea[i] - eb[i];
  }
  return ea.length - eb.length;
}

function storageError(error, extra = {}) {
  return { ok: false, error, ...extra };
}

function mapStorageException(err, neededBytes = 0) {
  if (err?.name === "NotFoundError") return storageError("NotFound");
  if (err?.name === "NotAllowedError" || err?.name === "SecurityError") {
    return storageError("Denied");
  }
  if (err?.name === "QuotaExceededError") {
    return storageError("QuotaExceeded", {
      neededBytes,
      availableBytes: null,
    });
  }
  if (err?.name === "AbortError") return storageError("Cancelled");
  if (err?.name === "OpfsUnavailable") return storageError("Unavailable", { message: err.message });
  // A body that ended before content-length said it would.
  if (err?.name === "IncompleteDownload") return storageError("Network");
  return storageError("Failed", { message: String(err?.message ?? err) });
}

/// Shared request execution over a blob backend. Backends
/// provide read/writeAtomic/append/remove/list/usage; fetch,
/// progress, cancellation, quota, and error taxonomy live
/// here so OPFS and the in-memory fake cannot drift.
function createStorageExecutor(backend, options = {}) {
  const inFlight = new Map();
  const fetchImpl = options.fetch ?? globalThis.fetch?.bind(globalThis);
  const resolveUrl =
    options.resolveUrl ?? ((request) => request.url ?? request.path);

  // Requests for one file run one at a time, in the order they
  // were made: the page starts them without waiting, and two
  // appends at once would overwrite each other.
  const tails = new Map();

  // Open packs. A handle is a small number the engine passes to
  // readRange; the key (packs/[checksum/]base) names the file
  // so a repeat Fetch answers the same handle and ReleasePack
  // finds it from the request alone.
  // Bytes a pack download needs, by key, for quota refusals.
  const packNeed = new Map();
  // Every pack key this session has asked for. Eviction never
  // touches these: they are the working set, not stale.
  const requestedKeys = new Set();
  const packsByHandle = new Map();
  const handleByKey = new Map();
  let nextPackHandle = 1;
  function adoptPack(key, file) {
    const known = handleByKey.get(key);
    if (known !== undefined) {
      file.close();
      return known;
    }
    const handle = nextPackHandle++;
    packsByHandle.set(handle, { key, file, size: file.size });
    handleByKey.set(key, handle);
    return handle;
  }
  function packValue(key, handle) {
    return {
      type: "Pack",
      handle,
      sizeBytes: packsByHandle.get(handle).size,
      persisted: Boolean(backend.isPersistent?.()),
    };
  }

  /// storage.read_range: fill `dst` (a view of module memory,
  /// taken fresh for this call) from pack `handle` at `offset`.
  /// Returns the bytes read, or -1 bad handle, -2 out of
  /// range, -3 I/O. A range inside the pack is read whole.
  function readRange(handle, offset, dst) {
    const pack = packsByHandle.get(handle);
    if (!pack) return -1;
    const at = Number(offset);
    if (!Number.isSafeInteger(at) || at < 0 || at > pack.size) return -2;
    const want = Math.min(dst.length, pack.size - at);
    if (want === 0) return 0;
    try {
      const view = want === dst.length ? dst : dst.subarray(0, want);
      return pack.file.read(view, at);
    } catch {
      return -3;
    }
  }

  function closeAll() {
    for (const pack of packsByHandle.values()) {
      try { pack.file.close(); } catch { /* already closed */ }
    }
    packsByHandle.clear();
    handleByKey.clear();
  }

  function execute(request, onProgress) {
    const key = `${request?.class}/${request?.path}`;
    const run = () => perform(request, onProgress);
    // An idle file starts at once, so it can be cancelled.
    const tail = tails.get(key);
    const result = tail ? tail.then(run, run) : run();
    tails.set(key, result);
    const forget = () => { if (tails.get(key) === result) tails.delete(key); };
    result.then(forget, forget);
    return result;
  }

  /// HTTP GET with progress. Settles { bytes } (whole body) or
  /// { result } for a refusal. Whole bodies are for small
  /// non-pack files; packs stream through fetchPack.
  async function openResponse(request, controller) {
    if (!fetchImpl) return { result: storageError("Unavailable") };
    if (controller.signal.aborted) return { result: storageError("Cancelled") };
    let response;
    try {
      response = await fetchImpl(resolveUrl(request), { signal: controller.signal });
    } catch (err) {
      if (err?.name === "AbortError") return { result: storageError("Cancelled") };
      return { result: storageError("Network") };
    }
    if (!response.ok) {
      return { result: storageError("HttpStatus", { status: response.status }) };
    }
    const totalHeader = response.headers?.get?.("content-length");
    return { response, totalBytes: totalHeader ? Number(totalHeader) : null };
  }

  async function* bodyChunks(response) {
    if (response.body?.getReader) {
      const reader = response.body.getReader();
      for (;;) {
        const { done, value: chunk } = await reader.read();
        if (done) return;
        yield chunk;
      }
    } else {
      yield new Uint8Array(await response.arrayBuffer());
    }
  }

  async function download(request, controller, onProgress) {
    const opened = await openResponse(request, controller);
    if (opened.result) return opened;
    const chunks = [];
    let received = 0;
    for await (const chunk of bodyChunks(opened.response)) {
      chunks.push(chunk);
      received += chunk.length;
      onProgress?.({ id: request.id, receivedBytes: received, totalBytes: opened.totalBytes });
    }
    const bytes = new Uint8Array(received);
    let at = 0;
    for (const chunk of chunks) { bytes.set(chunk, at); at += chunk.length; }
    return { bytes };
  }

  /// Free room for `keepKey` by deleting cached packs nothing in
  /// this session asked for. Tier 1: other versions of the same
  /// file (packs/<old-checksum>/<base>). Tier 2: any other pack
  /// not requested or open here. A pack another tab holds open
  /// refuses removal and is skipped. Returns what was deleted,
  /// with sizes, so the console says exactly what went.
  async function evictStale(keepKey, tier) {
    const base = keepKey.split("/").at(-1);
    const evicted = [];
    let names;
    try { names = await backend.list("packs/"); } catch { return evicted; }
    for (const name of names.sort(bytewiseCompare)) {
      if (name === keepKey || requestedKeys.has(name) || handleByKey.has(name)) continue;
      if (tier === 1 && name.split("/").at(-1) !== base) continue;
      try {
        const bytes = (await backend.size?.(name)) ?? 0;
        await backend.remove(name);
        evicted.push({ key: name, bytes });
      } catch {
        // held by another tab, or already gone
      }
    }
    return evicted;
  }

  /// Fetch of a pack: an open handle, the stored file, or a
  /// download streamed into storage, answered as Pack. The
  /// archive is never held here: one network chunk at a time
  /// is the most that is in memory.
  async function fetchPack(request, key, controller, onProgress) {
    const known = handleByKey.get(key);
    if (known !== undefined) {
      const size = packsByHandle.get(known).size;
      onProgress?.({ id: request.id, receivedBytes: size, totalBytes: size });
      return packValue(key, known);
    }
    // A lock conflict or I/O error opening a stored pack
    // throws: a miss would download over a file another tab
    // holds. Only absence is a miss.
    let file = await backend.openPack(key);
    if (file) {
      onProgress?.({ id: request.id, receivedBytes: file.size, totalBytes: file.size });
      return packValue(key, adoptPack(key, file));
    }
    // Not stored: download into storage. When storage is full,
    // stale packs are evicted tier by tier and the download is
    // started again; a pack that still does not fit fails with
    // the numbers, never into memory.
    let tier = 0;
    for (;;) {
      const opened = await openResponse(request, controller);
      if (opened.result) return opened;
      let received = 0;
      packNeed.set(key, opened.totalBytes ?? 0);
      const counted = (async function* () {
        for await (const chunk of bodyChunks(opened.response)) {
          received += chunk.length;
          yield chunk;
          onProgress?.({ id: request.id, receivedBytes: received, totalBytes: opened.totalBytes });
        }
        if (opened.totalBytes !== null && received !== opened.totalBytes) {
          const err = new Error(`${key}: body ended at ${received} of ${opened.totalBytes} bytes`);
          err.name = "IncompleteDownload";
          throw err;
        }
      })();
      try {
        file = await backend.installPack(key, counted, opened.totalBytes);
        return packValue(key, adoptPack(key, file));
      } catch (err) {
        if (err?.name !== "QuotaExceededError" || controller.signal.aborted) throw err;
        let evicted = [];
        while (evicted.length === 0 && tier < 2) evicted = await evictStale(key, ++tier);
        const quota = await backend.quota().catch(() => null);
        const available = quota?.quotaBytes == null ? "unknown" : Math.max(0, quota.quotaBytes - quota.usageBytes);
        if (evicted.length === 0) throw err;
        const freed = evicted.reduce((sum, e) => sum + e.bytes, 0);
        console.warn(
          `pack storage is full for ${key} (needs ${opened.totalBytes ?? "unknown"} bytes, ` +
          `${available} available after eviction): evicted ${evicted.length} stale pack(s), ` +
          `${freed} bytes: ${evicted.map((e) => e.key).join(", ")}; retrying the download`,
        );
        received = 0;
      }
    }
  }

  async function perform(request, onProgress) {
    const segments = storagePathSegments(request?.path);
    if (!segments) {
      return { id: request?.id, result: storageError("Denied") };
    }
    // A pack request that names its expected checksum is keyed
    // packs/<checksum>/<base>, so a cached copy of another build
    // is never served for it. The checksum is one path segment
    // of word characters; anything else is refused, not
    // sanitized. Without one the key is unchanged.
    const checksum = request.checksum ?? null;
    if (checksum !== null && (request.class !== "PackCache" || !/^[0-9A-Za-z_-]+$/.test(checksum))) {
      return { id: request.id, result: storageError("Denied") };
    }
    const key = checksum !== null
      ? packCacheKey(segments.join("/"), checksum)
      : `${request.class === "PackCache" ? "packs" : "user"}/${segments.join("/")}`;
    const controller = new AbortController();
    inFlight.set(request.id, controller);
    if (request.class === "PackCache" && request.kind === "Fetch") requestedKeys.add(key);
    try {
      let value;
      switch (request.kind) {
        case "Read": {
          const bytes = await backend.read(key);
          if (!bytes) return { id: request.id, result: storageError("NotFound") };
          value = { type: "Bytes", bytes };
          break;
        }
        case "Write": {
          const persisted = await backend.writeAtomic(key, request.bytes ?? new Uint8Array());
          value = { type: "Written", persisted: Boolean(persisted) };
          break;
        }
        case "Append": {
          const persisted = await backend.append(key, request.bytes ?? new Uint8Array());
          value = { type: "Written", persisted: Boolean(persisted) };
          break;
        }
        case "Flush": {
          const persisted = await backend.flush(key);
          value = { type: "Written", persisted: Boolean(persisted) };
          break;
        }
        case "Delete":
          await backend.remove(key);
          value = { type: "Done" };
          break;
        case "List": {
          const prefix = key.endsWith("/") ? key : `${key}/`;
          const names = (await backend.list(prefix))
            .map((name) => name.slice(prefix.length))
            .sort(bytewiseCompare);
          value = { type: "Names", names };
          break;
        }
        case "Quota": {
          const quota = await backend.quota();
          value = { type: "Quota", ...quota };
          break;
        }
        case "Fetch": {
          if (request.class === "PackCache") {
            value = await fetchPack(request, key, controller, onProgress);
            if (value.result) return { id: request.id, result: value.result };
            break;
          }
          const fetched = await download(request, controller, onProgress);
          if (fetched.result) return { id: request.id, result: fetched.result };
          value = { type: "Bytes", bytes: fetched.bytes };
          break;
        }
        case "ReleasePack": {
          const handle = request.class === "PackCache" ? handleByKey.get(key) : undefined;
          if (handle === undefined) {
            return {
              id: request.id,
              result: storageError("Failed", {
                message: `ReleasePack: no open pack for ${key}`,
              }),
            };
          }
          packsByHandle.get(handle).file.close();
          packsByHandle.delete(handle);
          handleByKey.delete(key);
          value = { type: "Done" };
          break;
        }
        default:
          return { id: request.id, result: storageError("Failed", { message: `unknown storage kind ${request.kind}` }) };
      }
      return { id: request.id, result: { ok: true, value } };
    } catch (err) {
      const result = mapStorageException(err, request.bytes?.length ?? 0);
      if (request.class === "PackCache" && request.kind === "Fetch") {
        // A pack that cannot rest in storage is not served from
        // memory: the failure is said here with its numbers, and
        // the engine logs the same completion.
        if (result.error === "QuotaExceeded") {
          const quota = await backend.quota().catch(() => null);
          result.neededBytes = packNeed.get(key) ?? 0;
          result.availableBytes = quota?.quotaBytes == null
            ? null
            : Math.max(0, quota.quotaBytes - quota.usageBytes);
        }
        console.error(`pack ${key} cannot be stored: ${JSON.stringify(result)} (${err?.name}: ${err?.message})`);
      }
      return { id: request.id, result };
    } finally {
      packNeed.delete(key);
      inFlight.delete(request.id);
    }
  }

  return {
    execute,
    readRange,
    closeAll,
    cancel(id) {
      const controller = inFlight.get(id);
      if (!controller) return false;
      controller.abort();
      return true;
    },
    persistence: () => backend.persistence(),
  };
}

/// In-memory backend with the same contract semantics. This
/// is the harness and test seam evidence: seeding and readback
/// go through the same requests the product host executes.
export function createMemoryStorageHost(options = {}) {
  const blobs = new Map();
  const quotaBytes = options.quotaBytes ?? null;
  const usage = () => [...blobs.values()].reduce((sum, b) => sum + b.length, 0);
  function checkQuota(key, nextLength) {
    if (quotaBytes === null) return;
    const replaced = blobs.get(key)?.length ?? 0;
    if (usage() - replaced + nextLength > quotaBytes) {
      const err = new Error("quota exceeded");
      err.name = "QuotaExceededError";
      throw err;
    }
  }
  const backend = {
    async read(key) { return blobs.get(key)?.slice() ?? null; },
    async size(key) { return blobs.get(key)?.length ?? null; },
    async writeAtomic(key, bytes) {
      checkQuota(key, bytes.length);
      blobs.set(key, bytes.slice());
      return options.persisted ?? false;
    },
    async append(key, bytes) {
      const old = blobs.get(key) ?? new Uint8Array();
      checkQuota(key, old.length + bytes.length);
      const next = new Uint8Array(old.length + bytes.length);
      next.set(old); next.set(bytes, old.length);
      blobs.set(key, next);
      return options.persisted ?? false;
    },
    async flush() { return options.persisted ?? false; },
    isPersistent() { return options.persisted ?? false; },
    // Packs in the fake: same open/install contract as OPFS,
    // over the blob map, so seeding and tests go through the
    // requests the product host executes.
    async openPack(key) {
      const bytes = blobs.get(key);
      if (!bytes) return null;
      return {
        size: bytes.length,
        read(dst, at) {
          const n = Math.min(dst.length, bytes.length - at);
          dst.set(bytes.subarray(at, at + n));
          return n;
        },
        close() {},
      };
    },
    async installPack(key, chunks, totalBytes) {
      if (totalBytes) checkQuota(key, totalBytes);
      const parts = [];
      let length = 0;
      for await (const chunk of chunks) {
        parts.push(chunk);
        length += chunk.length;
      }
      checkQuota(key, length);
      const bytes = new Uint8Array(length);
      let at = 0;
      for (const part of parts) { bytes.set(part, at); at += part.length; }
      blobs.set(key, bytes);
      return backend.openPack(key);
    },
    async remove(key) { blobs.delete(key); },
    async list(prefix) {
      return [...blobs.keys()].filter((key) => key.startsWith(prefix));
    },
    async quota() {
      return {
        usageBytes: usage(),
        quotaBytes,
        persistent: options.persisted ?? false,
      };
    },
    async persistence() {
      return {
        type: "StoragePersistence",
        persistent: options.persisted ?? false,
        usageBytes: usage(),
        quotaBytes,
      };
    },
  };
  return { ...createStorageExecutor(backend, options), blobs };
}

/// OPFS backend. Both classes live under one origin-private
/// root, packs/ and user/. Whole-blob writes go to a temp
/// sibling then rename over the target, so a tab close
/// mid-write leaves old bytes or new bytes. Append opens the
/// existing file and seeks to its end. Flush closes the
/// writable, which is the OPFS commit point.
///
/// Packs are different: they stream into a temp file through a
/// sync access handle, are renamed over the target, and are
/// then opened for synchronous range reads. Sync access
/// handles exist only in dedicated workers, so openPack and
/// installPack refuse anywhere else. Opening is read-only
/// where the browser has modes, so several tabs can play from
/// one cache; elsewhere the handle is exclusive and a second
/// tab retries a bounded time, then fails with a named cause.
export function createOpfsStorageHost(options = {}) {
  const nav = options.navigator ?? globalThis.navigator;
  let rootPromise = null;
  let persistent = false;

  async function root() {
    if (!nav?.storage?.getDirectory) {
      const err = new Error(
        "OPFS is unavailable (navigator.storage.getDirectory is missing, or this is not a secure context); " +
        "packs cannot rest in storage and are not held in memory instead",
      );
      err.name = "OpfsUnavailable";
      throw err;
    }
    rootPromise ??= nav.storage.getDirectory();
    return rootPromise;
  }
  async function directory(segments, create = false) {
    let dir = await root();
    for (const segment of segments) {
      dir = await dir.getDirectoryHandle(segment, { create });
    }
    return dir;
  }
  async function fileHandle(key, create = false) {
    const segments = key.split("/");
    const dir = await directory(segments.slice(0, -1), create);
    return dir.getFileHandle(segments.at(-1), { create });
  }
  async function writeHandle(handle, bytes, append = false) {
    const writable = await handle.createWritable({ keepExistingData: append });
    try {
      if (append) await writable.seek((await handle.getFile()).size);
      await writable.write(bytes);
      await writable.close();
    } catch (err) {
      await writable.abort?.().catch(() => {});
      throw err;
    }
  }
  // createSyncAccessHandle in a worker. `mode` undefined is
  // the browser default (exclusive read-write).
  async function createSync(handle, mode) {
    if (typeof handle.createSyncAccessHandle !== "function") {
      const err = new Error("sync access handles exist only in a dedicated worker");
      err.name = "NotSupportedError";
      throw err;
    }
    return mode ? handle.createSyncAccessHandle({ mode }) : handle.createSyncAccessHandle();
  }
  // Read-only first (many tabs, one cache); a lock held by
  // another tab is retried a bounded time because it is often
  // that tab's own handle closing, then reported with the file.
  const LOCK_RETRIES = options.lockRetries ?? 6;
  const LOCK_RETRY_MS = options.lockRetryMs ?? 250;
  async function openSyncPack(handle, key) {
    let access = null;
    for (let attempt = 0; ; attempt++) {
      try {
        access = await createSync(handle, "read-only");
        break;
      } catch (err) {
        if (err?.name === "NoModificationAllowedError" && attempt < LOCK_RETRIES) {
          await new Promise((resolve) => setTimeout(resolve, LOCK_RETRY_MS));
          continue;
        }
        if (err?.name === "NoModificationAllowedError") {
          const failure = new Error(
            `${key} is locked by another tab and this browser cannot open it read-only; ` +
            `waited ${LOCK_RETRIES * LOCK_RETRY_MS} ms. Close the other tab and reload.`,
          );
          failure.name = "NoModificationAllowedError";
          throw failure;
        }
        throw err;
      }
    }
    return {
      size: access.getSize(),
      read: (dst, at) => access.read(dst, { at }),
      close: () => access.close(),
    };
  }
  // The rename fallback: copy temp over target in 1 MiB steps.
  async function copyOver(dir, temp, name) {
    const target = await dir.getFileHandle(name, { create: true });
    const from = await createSync(temp, undefined);
    try {
      const to = await createSync(target, undefined);
      try {
        const buffer = new Uint8Array(1 << 20);
        to.truncate(0);
        for (let at = 0; ; ) {
          const n = from.read(buffer, { at });
          if (n === 0) break;
          to.write(n === buffer.length ? buffer : buffer.subarray(0, n), { at });
          at += n;
        }
        to.flush();
      } finally {
        to.close();
      }
    } finally {
      from.close();
    }
  }
  const backend = {
    async read(key) {
      try {
        const file = await (await fileHandle(key)).getFile();
        return new Uint8Array(await file.arrayBuffer());
      } catch (err) {
        if (err?.name === "NotFoundError") return null;
        throw err;
      }
    },
    async size(key) {
      try {
        return (await (await fileHandle(key)).getFile()).size;
      } catch (err) {
        if (err?.name === "NotFoundError") return null;
        throw err;
      }
    },
    async writeAtomic(key, bytes) {
      const segments = key.split("/");
      const dir = await directory(segments.slice(0, -1), true);
      const name = segments.at(-1);
      const tempName = `.${name}.tmp-${Math.random().toString(36).slice(2)}`;
      const temp = await dir.getFileHandle(tempName, { create: true });
      try {
        await writeHandle(temp, bytes);
        if (typeof temp.move === "function") {
          await temp.move(dir, name);
        } else {
          // No rename in this browser: copy over the target,
          // then remove the temp. Atomicity degrades to the
          // writable swap-file commit; named, not hidden.
          const target = await dir.getFileHandle(name, { create: true });
          await writeHandle(target, bytes);
          await dir.removeEntry(tempName);
        }
      } catch (err) {
        await dir.removeEntry(tempName).catch(() => {});
        throw err;
      }
      return persistent;
    },
    async append(key, bytes) {
      await writeHandle(await fileHandle(key, true), bytes, true);
      return persistent;
    },
    async flush() { return persistent; },
    isPersistent() { return persistent; },
    async openPack(key) {
      let handle;
      try {
        handle = await fileHandle(key);
      } catch (err) {
        if (err?.name === "NotFoundError" || err?.name === "TypeMismatchError") return null;
        throw err;
      }
      return openSyncPack(handle, key);
    },
    async installPack(key, chunks, totalBytes) {
      const segments = key.split("/");
      const dir = await directory(segments.slice(0, -1), true);
      const name = segments.at(-1);
      const tempName = `.${name}.tmp-${Math.random().toString(36).slice(2)}`;
      const temp = await dir.getFileHandle(tempName, { create: true });
      try {
        const sync = await createSync(temp, undefined);
        try {
          let at = 0;
          for await (const chunk of chunks) {
            const wrote = sync.write(chunk, { at });
            if (wrote !== chunk.length) {
              const err = new Error(`${key}: short write ${wrote} of ${chunk.length} bytes at ${at}`);
              err.name = "QuotaExceededError";
              throw err;
            }
            at += wrote;
          }
          sync.flush();
        } finally {
          sync.close();
        }
        if (typeof temp.move === "function") {
          try {
            await temp.move(dir, name);
          } catch (err) {
            // Another tab installed the same pack and holds
            // it open: its file is the one to use.
            if (err?.name !== "NoModificationAllowedError") throw err;
            await dir.removeEntry(tempName).catch(() => {});
          }
        } else {
          // No rename in this browser: copy the temp over the
          // target, then remove it. Atomicity degrades to the
          // copy; named, not hidden.
          await copyOver(dir, temp, name);
          await dir.removeEntry(tempName);
        }
      } catch (err) {
        await dir.removeEntry(tempName).catch(() => {});
        throw err;
      }
      const file = await backend.openPack(key);
      if (!file) throw new Error(`${key}: missing after install`);
      if (totalBytes && file.size !== totalBytes) {
        file.close();
        const err = new Error(`${key}: stored ${file.size} of ${totalBytes} bytes`);
        err.name = "IncompleteDownload";
        throw err;
      }
      return file;
    },
    async remove(key) {
      const segments = key.split("/");
      try {
        const dir = await directory(segments.slice(0, -1));
        await dir.removeEntry(segments.at(-1));
      } catch (err) {
        if (err?.name !== "NotFoundError") throw err;
      }
    },
    async list(prefix) {
      const names = [];
      async function walk(dir, at) {
        for await (const [name, handle] of dir.entries()) {
          if (name.startsWith(".") && name.includes(".tmp-")) continue;
          if (handle.kind === "directory") await walk(handle, `${at}${name}/`);
          else names.push(`${at}${name}`);
        }
      }
      try {
        await walk(await directory(prefix.replace(/\/$/, "").split("/")), prefix);
      } catch (err) {
        if (err?.name !== "NotFoundError") throw err;
      }
      return names;
    },
    async quota() {
      const estimate = await nav?.storage?.estimate?.().catch(() => null);
      return {
        usageBytes: estimate?.usage ?? 0,
        quotaBytes: estimate?.quota ?? null,
        persistent,
      };
    },
    async persistence() {
      await root();
      // Persist denial is a capability fact for the console,
      // reported, never discovered by losing a config.
      persistent = Boolean(await nav?.storage?.persist?.().catch(() => false));
      const quota = await backend.quota();
      return { type: "StoragePersistence", persistent, ...quota };
    },
  };
  return createStorageExecutor(backend, options);
}

/// Demo recording sink. Chunks stream in during recording;
/// finish hands one Blob to the browser download path. Demo
/// bytes are never retained in OPFS. The download leg is
/// injectable for tests and embedders.
export function createDemoDownloadSink(name, options = {}) {
  const chunks = [];
  let bytes = 0;
  return {
    append(chunk) {
      chunks.push(chunk.slice());
      bytes += chunk.length;
    },
    bytesWritten: () => bytes,
    finish() {
      const blob = new Blob(chunks, { type: "application/octet-stream" });
      const download = options.download ?? ((blobValue, fileName) => {
        const url = URL.createObjectURL(blobValue);
        const anchor = document.createElement("a");
        anchor.href = url;
        anchor.download = fileName;
        anchor.click();
        setTimeout(() => URL.revokeObjectURL(url), 0);
      });
      download(blob, name);
      chunks.length = 0;
      return { name, bytes };
    },
  };
}

/// Demo playback input: the user supplies the file. Whether
/// an import-into-storage step exists later is an open
/// decision; today bytes go straight to the engine.
export async function readSuppliedDemo(file) {
  return {
    name: file.name,
    bytes: new Uint8Array(await file.arrayBuffer()),
  };
}

// E4.4 browser host legs beside the SDL input, window, and
// GL context bodies. Deletions are held: nothing here is
// wired into the product build yet, and the SDL legs keep
// owning the shipped page until the flip verdict.
//
// Values mirror rust/host-web/src/contract.rs. Event and
// request objects carry the Rust variant name in `type` and
// camelCase fields, so the bridge that eventually feeds the
// wasm module maps names, not meanings:
//
//   { type: "Key", key, down, repeat, timeMs }
//   { type: "Text", text, timeMs }
//   { type: "MouseMotion", dx, dy, timeMs }
//   { type: "PointerAt", x, y, timeMs } canvas pixels, unlocked only
//   { type: "MouseButton", button, down, timeMs }
//   { type: "Wheel", dx, dy, timeMs }
//   { type: "Resize", size: { width, height, scaleMilli } }
//   { type: "Focus", focused } / { type: "Visibility", visible }
//   { type: "ControllerConnected", id } and Disconnected
//   { type: "DropFile", name, bytes } with bytes a Uint8Array
//   { type: "DropRejected", name, sizeBytes, reason }
//   { type: "Paste", text }
//   { type: "ClipboardRead", id, result } where result is
//     { ok: true, text } or { ok: false, error }
//   { type: "TextComposition", text, cursor }
//   { type: "PointerLockChanged", locked, outcome }
//   { type: "FullscreenChanged", fullscreen, outcome }
//   { type: "GlContextCreated", capabilities, canvas }
//   { type: "GlContextLost" }
//
// Enum values are the Rust variant spellings ("Granted",
// "Denied", "RevokedByUser", "Unsupported", "Standard",
// "NonStandard", "TooLarge", "Directory", "Unreadable").
//
// MouseButton.button is zero-based in engine K_MOUSE order:
// 0 left (K_MOUSE1), 1 right, 2 middle, 3 back, 4 forward.
// The DOM order (left, middle, right) is translated here so
// no consumer has to know it, and the adapter adds
// K_MOUSE1. Wheel dx/dy are whole wheel steps in SDL sign:
// dy positive is wheel up (K_MWHEELUP in the adapter), so
// the DOM deltaY sign flips here. Sub-step trackpad deltas
// accumulate host-side instead of vanishing.
//
// Nothing calls into the engine from a DOM callback. Every
// arrival queues, drainFrame(nowMs) hands back one
// FrameInput-shaped value, and execute(request) runs one
// HostRequest-shaped value after the step returns. Async
// outcomes (pointer lock, fullscreen, clipboard, drops) land
// in the queue as events; the executor promise only reports
// whether the request was accepted or refused up front.

/// Largest dropped file delivered as bytes. Mirrors
/// MAX_DROP_BYTES in the contract: a larger file is rejected
/// whole, never truncated and never read.
export const MAX_DROP_BYTES = 64 * 1024 * 1024;

export function dropAccepted(sizeBytes) {
  return sizeBytes <= MAX_DROP_BYTES;
}

// Engine key numbers from engine/code/client/keycodes.h.
// Normal keys are lowercased ASCII; the named block starts
// at K_COMMAND 128. Backquote maps to K_CONSOLE (371), the
// pseudo-key that brings the console down, not to '`' (96):
// the physical key toggles the console on every layout,
// which is what SDL delivered for the grave key. The cost
// is that a bind on '`' never fires from this host; the
// console key is the behavior players observe.
const KEY_CODE_MAP = {
  Tab: 9,
  Enter: 13,
  Escape: 27,
  Space: 32,
  Backspace: 127,
  MetaLeft: 128,
  MetaRight: 128,
  OSLeft: 128,
  OSRight: 128,
  CapsLock: 129,
  Pause: 131,
  ArrowUp: 132,
  ArrowDown: 133,
  ArrowLeft: 134,
  ArrowRight: 135,
  AltLeft: 136,
  AltRight: 136,
  ControlLeft: 137,
  ControlRight: 137,
  ShiftLeft: 138,
  ShiftRight: 138,
  Insert: 139,
  Delete: 140,
  PageDown: 141,
  PageUp: 142,
  Home: 143,
  End: 144,
  Numpad7: 160,
  Numpad8: 161,
  Numpad9: 162,
  Numpad4: 163,
  Numpad5: 164,
  Numpad6: 165,
  Numpad1: 166,
  Numpad2: 167,
  Numpad3: 168,
  NumpadEnter: 169,
  Numpad0: 170,
  NumpadDecimal: 171,
  NumpadDivide: 172,
  NumpadSubtract: 173,
  NumpadAdd: 174,
  NumLock: 175,
  NumpadMultiply: 176,
  NumpadEqual: 177,
  PrintScreen: 333,
  ScrollLock: 335,
  ContextMenu: 337,
  Backquote: 371,
  Minus: 45,
  Equal: 61,
  BracketLeft: 91,
  BracketRight: 93,
  Backslash: 92,
  IntlBackslash: 92,
  Semicolon: 59,
  Quote: 39,
  Comma: 44,
  Period: 46,
  Slash: 47,
};

const KEY_NAME_MAP = {
  Tab: 9,
  Enter: 13,
  Escape: 27,
  Esc: 27,
  " ": 32,
  Spacebar: 32,
  Backspace: 127,
  CapsLock: 129,
  Pause: 131,
  ArrowUp: 132,
  ArrowDown: 133,
  ArrowLeft: 134,
  ArrowRight: 135,
  Alt: 136,
  Control: 137,
  Shift: 138,
  Insert: 139,
  Delete: 140,
  PageDown: 141,
  PageUp: 142,
  Home: 143,
  End: 144,
  Meta: 128,
  ContextMenu: 337,
  PrintScreen: 333,
  ScrollLock: 335,
  NumLock: 175,
  Dead: null,
  Unidentified: null,
  Process: null,
};

/// Engine key number for a keyboard event shape, or null
/// when the host has no engine key for it. Physical `code`
/// wins so binds follow key position across layouts; the
/// layout-dependent character arrives as a Text event.
/// `key` is the fallback for virtual keyboards that report
/// no code: a single ASCII character lowercases to itself.
export function engineKeyForEvent({ code, key } = {}, { apple = false } = {}) {
  if (code === "MetaLeft" || code === "MetaRight" ||
      code === "OSLeft" || code === "OSRight") {
    // SDL delivered K_COMMAND on Apple platforms and
    // K_SUPER (329) elsewhere; keep the split.
    return apple ? 128 : 329;
  }
  if (code) {
    if (code in KEY_CODE_MAP) return KEY_CODE_MAP[code];
    let match = /^Key([A-Z])$/.exec(code);
    if (match) return match[1].toLowerCase().charCodeAt(0);
    match = /^Digit([0-9])$/.exec(code);
    if (match) return 48 + Number(match[1]);
    match = /^F([1-9]|1[0-5])$/.exec(code);
    if (match) return 144 + Number(match[1]);
  }
  if (key) {
    if (key in KEY_NAME_MAP) return KEY_NAME_MAP[key];
    const match = /^F([1-9]|1[0-5])$/.exec(key);
    if (match) return 144 + Number(match[1]);
    if ([...key].length === 1) {
      const lowered = key.toLowerCase();
      const codePoint = lowered.codePointAt(0);
      if (codePoint < 128) return codePoint;
    }
  }
  return null;
}

/// DOM MouseEvent.button to the contract button number
/// (zero-based K_MOUSE order), or null for buttons the
/// engine has no name for.
export function engineMouseButton(domButton) {
  const table = [0, 2, 1, 3, 4];
  return Number.isInteger(domButton) && domButton in table
    ? table[domButton]
    : null;
}

/// Whole wheel steps from one DOM wheel delta, carrying the
/// sub-step remainder. deltaMode 0 is pixels (100 per step,
/// the common notch), 1 is lines (3 per step), 2 is pages
/// (1 step per page; magnitude beyond sign is not useful
/// input for weapon cycling). Sign is preserved both ways.
export function wheelSteps(delta, deltaMode, remainder = 0) {
  const scale = deltaMode === 1 ? 3 : deltaMode === 2 ? 1 : 100;
  const total = remainder + (delta || 0);
  const steps = Math.trunc(total / scale);
  return { steps, remainder: total - steps * scale };
}

/// CanvasSize value from CSS size and device pixel ratio.
/// The engine renders at device pixels; scaleMilli is
/// device pixels per CSS pixel times 1000.
export function canvasSizeFor(cssWidth, cssHeight, devicePixelRatio) {
  const scale =
    Number.isFinite(devicePixelRatio) && devicePixelRatio > 0
      ? devicePixelRatio
      : 1;
  return {
    width: Math.max(0, Math.round((cssWidth || 0) * scale)),
    height: Math.max(0, Math.round((cssHeight || 0) * scale)),
    scaleMilli: Math.round(scale * 1000),
  };
}

/// CSS cursor for a contract CursorShape value.
export function cursorCssFor(shape) {
  const table = {
    Default: "default",
    Pointer: "pointer",
    Text: "text",
    Crosshair: "crosshair",
    None: "none",
  };
  return table[shape] ?? "default";
}

function clampUnit(value) {
  if (!Number.isFinite(value)) return 0;
  return Math.max(-1, Math.min(1, value));
}

function axisToI16(value) {
  const unit = clampUnit(value);
  return unit < 0 ? Math.round(unit * 32768) : Math.round(unit * 32767);
}

/// ControllerSnapshot value from a Gamepad-shaped object.
/// A standard mapping fills buttons, axes, and triggers; a
/// non-standard pad reports raw counts and zeroed state, per
/// the contract, until a mapping exists for it.
export function gamepadSnapshot(pad) {
  const buttons = pad?.buttons ?? [];
  const axes = pad?.axes ?? [];
  const standard = pad?.mapping === "standard";
  let mask = 0;
  const triggers = [0, 0];
  if (standard) {
    for (let i = 0; i < Math.min(buttons.length, 17); i++) {
      if (buttons[i]?.pressed) mask |= 1 << i;
    }
    for (let i = 0; i < 2; i++) {
      const value = clampUnit(Math.max(0, buttons[6 + i]?.value ?? 0));
      triggers[i] = Math.round(value * 65535);
    }
  }
  return {
    id: (pad?.index ?? 0) >>> 0,
    connected: pad?.connected !== false,
    mapping: standard ? "Standard" : "NonStandard",
    buttonCount: Math.min(255, buttons.length),
    axisCount: Math.min(255, axes.length),
    buttons: mask >>> 0,
    axes: standard
      ? [0, 1, 2, 3].map((i) => axisToI16(axes[i] ?? 0))
      : [0, 0, 0, 0],
    triggers,
  };
}

/// GlCapabilities value read from a WebGL context. Version
/// comes from the VERSION string; extension flags name the
/// extensions the renderer checks, and the full list rides
/// along for the console. maxTextureUnits is the combined
/// unit count, the number shader programs are limited by.
export function glCapabilitiesFromContext(gl) {
  const param = (name, fallback) => {
    try {
      const value = gl.getParameter(gl[name] ?? fallback);
      return value ?? null;
    } catch {
      return null;
    }
  };
  const versionText = String(param("VERSION", 0x1f02) ?? "");
  const versionMatch = /WebGL\s+(\d+)(?:\.(\d+))?/.exec(versionText);
  const versionMajor = versionMatch ? Number(versionMatch[1]) : 1;
  const versionMinor = versionMatch ? Number(versionMatch[2] ?? 0) : 0;
  let extensions = [];
  try {
    extensions = [...(gl.getSupportedExtensions() ?? [])];
  } catch {
    extensions = [];
  }
  const has = (...names) => names.some((name) => extensions.includes(name));
  return {
    versionMajor,
    versionMinor,
    maxTextureSize: param("MAX_TEXTURE_SIZE", 0x0d33) ?? 0,
    maxTextureUnits:
      param("MAX_COMBINED_TEXTURE_IMAGE_UNITS", 0x8b4d) ??
      param("MAX_TEXTURE_IMAGE_UNITS", 0x8872) ??
      0,
    anisotropicFiltering: has(
      "EXT_texture_filter_anisotropic",
      "WEBKIT_EXT_texture_filter_anisotropic",
      "MOZ_EXT_texture_filter_anisotropic",
    ),
    floatColorBuffer: has("EXT_color_buffer_float"),
    depthTexture: versionMajor >= 2 || has("WEBGL_depth_texture"),
    extensions,
  };
}

/// The requests only the page can run: they touch the document,
/// the window, the gamepads, the clipboard, or an AudioContext,
/// none of which a worker has. The worker's host forwards these
/// to the page's host and runs every other request itself.
export const DOM_REQUEST_TYPES = new Set([
  "SetWindowTitle", "SetCursor", "SetTextInput", "SetPointerLock",
  "SetFullscreen", "Rumble", "WriteClipboard", "ReadClipboard",
  "OpenAudioOutput", "SubmitAudio", "CloseAudioOutput", "SetAudioCapture",
]);

/// Attach the browser host legs to a canvas. Options inject
/// the platform for tests and embedders: window, document,
/// navigator, now (monotonic ms), capacity (event queue
/// bound, default 1024), ResizeObserver (null disables),
/// capabilities (overrides merged over the detected set),
/// and onLog / onPresent / onFatal / onExit callbacks for
/// the requests that are pure presentation.
///
/// The returned host is the contract surface:
/// capabilities(), drainFrame(nowMs), execute(request),
/// executeRequests(list), queue(event) for embedder
/// arrivals, dropped(), pending(), size(), gl(), detach().
/// detach removes every listener, the IME element, and any
/// pointer lock or fullscreen this host holds; it is
/// idempotent, and arrivals after detach are ignored.
///
/// The engine runs in a worker, so two hosts attach, one on each
/// side of the thread boundary, and these options say which
/// legs each owns:
///   main thread (the DOM side): storage: null (no storage
///   leg), applySize(size) (the canvas was transferred, its
///   backing store belongs to the worker), onQueued() (an
///   event arrived, so the page can post it at once).
///   worker (the device side): sizeSource() (the size the main
///   thread measured; this host never queues Resize itself),
///   forward { types, send } (requests the DOM owns are sent
///   to the main thread instead of run here).
export function attachBrowserHost(canvas, options = {}) {
  const win = options.window ?? globalThis.window ?? globalThis;
  const doc = options.document ?? win.document ?? globalThis.document;
  const nav = options.navigator ?? win.navigator ?? globalThis.navigator;
  const nowMs = () =>
    Math.floor(options.now ? options.now() : performance.now()) >>> 0;
  // options.eventTime overrides the DOM event stamp (the
  // debug page's manual stepping stamps input with its
  // synthetic clock so a run does not depend on wall time).
  const eventTime = options.eventTime ?? ((event) =>
    Number.isFinite(event?.timeStamp)
      ? Math.floor(event.timeStamp) >>> 0
      : nowMs());
  const capacity = Math.max(1, options.capacity ?? 1024);
  const applePlatform = /Mac|iPhone|iPad|iPod/.test(
    nav?.userAgentData?.platform ?? nav?.platform ?? "",
  );

  let detached = false;
  const queue = [];
  let droppedCount = 0;
  // Releases evicted by overflow are synthesized at the head
  // of the next drain, mirroring the Rust EventQueue rule:
  // a key or button must never stick down because its
  // release fell out of a full queue.
  const evictedKeyReleases = new Set();
  const evictedButtonReleases = new Set();
  // Storage completions and latest progress per fetch id,
  // drained as FrameInput legs. The storage host is the
  // OPFS executor unless the embedder injects one (harness
  // seeding uses the memory host through the same requests).
  const storageHost = options.storage === null
    ? null
    : options.storage ?? createOpfsStorageHost({ navigator: nav });
  const mumbleOffer = options.mumble ?? createMumbleOffer();
  let presentCount = 0;
  let gammaValues = null;
  const storageCompletions = [];
  const storageProgress = new Map();
  const randomCompletions = [];
  let audioOut = null;
  let audioCapture = null;
  let lastUnderruns = 0;
  // A harness page turns the fact off (`persistenceFact: false`):
  // the browser's persistence grant is environment state, and
  // a console line it prints must not reach captured frames.
  if (options.persistenceFact !== false && storageHost &&
      (options.storage || typeof nav?.storage?.getDirectory === "function")) {
    storageHost.persistence?.()
      .then((fact) => enqueue(fact))
      .catch((err) => console.error(`storage persistence unavailable: ${err?.message ?? err}`));
  }

  function enqueue(event) {
    if (detached) return false;
    queue.push(event);
    options.onQueued?.();
    while (queue.length > capacity) {
      const evicted = queue.shift();
      droppedCount++;
      if (evicted.type === "Key" && !evicted.down) {
        evictedKeyReleases.add(evicted.key);
      }
      if (evicted.type === "MouseButton" && !evicted.down) {
        evictedButtonReleases.add(evicted.button);
      }
    }
    return true;
  }

  // Listener registry so detach removes exactly what attach
  // added, on exactly the targets it added them to.
  const listeners = [];
  function listen(target, type, handler, listenerOptions) {
    if (!target?.addEventListener) return;
    target.addEventListener(type, handler, listenerOptions);
    listeners.push([target, type, handler, listenerOptions]);
  }

  // Canvas size and DPR. The host owns the backing store:
  // canvas.width/height track device pixels, and a Resize
  // event queues whenever the device-pixel size or the
  // scale changes. ResizeObserver and window resize call
  // checkSize promptly; drainFrame also polls, which catches
  // DPR changes (browser zoom, moving across monitors) that
  // fire neither reliably.
  let lastSize = null;
  function currentSize() {
    const cssWidth = canvas.clientWidth || canvas.width || 0;
    const cssHeight = canvas.clientHeight || canvas.height || 0;
    return canvasSizeFor(cssWidth, cssHeight, win.devicePixelRatio);
  }
  // The size comes from the page's measure, or from the main
  // thread when this host runs in the worker (sizeSource); the
  // backing store is set here, or by the page's applySize when
  // the canvas belongs to the worker. Only the measuring host
  // queues Resize.
  function checkSize(force = false) {
    if (detached) return lastSize;
    const size = options.sizeSource ? options.sizeSource() : currentSize();
    if (options.applySize) {
      options.applySize(size);
    } else {
      if (size.width > 0 && canvas.width !== size.width) {
        canvas.width = size.width;
      }
      if (size.height > 0 && canvas.height !== size.height) {
        canvas.height = size.height;
      }
    }
    const changed =
      !lastSize ||
      size.width !== lastSize.width ||
      size.height !== lastSize.height ||
      size.scaleMilli !== lastSize.scaleMilli;
    lastSize = size;
    if ((changed || force) && !options.sizeSource) enqueue({ type: "Resize", size });
    return size;
  }
  checkSize(true);
  listen(win, "resize", () => checkSize());
  const ResizeObserverCtor =
    "ResizeObserver" in options
      ? options.ResizeObserver
      : globalThis.ResizeObserver;
  let resizeObserver = null;
  if (ResizeObserverCtor) {
    try {
      resizeObserver = new ResizeObserverCtor(() => checkSize());
      resizeObserver.observe(canvas);
    } catch {
      resizeObserver = null;
    }
  }
  // A resolution media query fires when DPR crosses the
  // value it was armed at; rearm after each change so zoom
  // steps keep reporting instead of only the first.
  let dprQuery = null;
  const armDprWatch = () => {
    if (!win.matchMedia || detached) return;
    try {
      dprQuery = win.matchMedia(
        `(resolution: ${win.devicePixelRatio || 1}dppx)`,
      );
      dprQuery.addEventListener?.("change", onDprChange);
    } catch {
      dprQuery = null;
    }
  };
  const onDprChange = () => {
    dprQuery?.removeEventListener?.("change", onDprChange);
    checkSize();
    armDprWatch();
  };
  armDprWatch();

  // Held input, for focus-loss release synthesis.
  const heldKeys = new Set();
  const heldButtons = new Set();
  function releaseHeld(timeMs) {
    for (const key of [...heldKeys].sort((a, b) => a - b)) {
      enqueue({ type: "Key", key, down: false, repeat: false, timeMs });
    }
    heldKeys.clear();
    for (const button of [...heldButtons].sort((a, b) => a - b)) {
      enqueue({ type: "MouseButton", button, down: false, timeMs });
    }
    heldButtons.clear();
  }

  // Keyboard and text. Key events carry engine numbers from
  // the physical code; Text carries the layout character.
  // Ctrl/Meta/Alt chords produce no layout text. Ctrl-letter
  // chords belong to the engine (binds and console editing,
  // as SDL delivered them) while it holds the mouse; Meta
  // chords and F12 always stay with the browser and devtools. Composition keydowns (isComposing, keyCode
  // 229) belong to the IME and queue nothing here.
  let composing = false;
  let pendingKeyText = null;
  function onKey(down) {
    return (event) => {
      if (composing || event.isComposing || event.keyCode === 229) return;
      const target = event.target;
      if (
        target &&
        target !== textElement &&
        (target.isContentEditable ||
          ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName))
      ) {
        return;
      }
      const key = engineKeyForEvent(event, { apple: applePlatform });
      const timeMs = eventTime(event);
      if (key !== null) {
        if (down) heldKeys.add(key);
        else heldKeys.delete(key);
        enqueue({
          type: "Key",
          key,
          down,
          repeat: Boolean(event.repeat),
          timeMs,
        });
        const ctrlLetter =
          event.ctrlKey && key >= 97 && key <= 122;
        // Without the mouse the player is not playing, so
        // reload, fullscreen and the other Ctrl chords work.
        const browserShortcut =
          (event.ctrlKey && (!ctrlLetter || !pointerLockHeld)) ||
          event.metaKey ||
          event.code === "F12" ||
          (!pointerLockHeld &&
            (event.code === "F5" || event.code === "F11"));
        if (!browserShortcut) event.preventDefault?.();
      }
      if (down && key === 127) {
        // SDL sent backspace as a Ctrl-H char event too;
        // console field editing reads the char, not the key.
        enqueue({ type: "Text", text: "\b", timeMs });
      } else if (
        down &&
        event.ctrlKey &&
        key !== null &&
        key >= 97 &&
        key <= 122
      ) {
        // Ctrl-letter char events (Ctrl-A home, Ctrl-E end
        // in field editing), as SDL delivered them.
        enqueue({
          type: "Text",
          text: String.fromCharCode(key - 96),
          timeMs,
        });
      } else if (
        down &&
        event.code !== "Backquote" &&
        !event.ctrlKey &&
        !event.metaKey &&
        !event.altKey &&
        typeof event.key === "string" &&
        [...event.key].length === 1
      ) {
        enqueue({ type: "Text", text: event.key, timeMs });
        pendingKeyText = { text: event.key, timeMs };
      }
    };
  }
  listen(win, "keydown", onKey(true));
  listen(win, "keyup", onKey(false));

  // Mouse. Motion listens on the window so pointer-locked
  // movement and drags outside the canvas keep reporting;
  // movementX/Y is the locked source, client deltas are the
  // fallback. Button down is canvas-only (clicks elsewhere
  // on the page are not game input), button up is window so
  // a release outside still lands.
  let lastClient = null;
  listen(win, "mousemove", (event) => {
    // A free mouse in a match turns nothing: it would stop at
    // the window's edge.
    if (mouseFree()) return;
    const overCanvas = !event.target || event.target === canvas;
    if (!pointerLockHeld && !overCanvas && heldButtons.size === 0) {
      if (typeof event.clientX === "number") {
        lastClient = { x: event.clientX, y: event.clientY };
      }
      return;
    }
    let dx;
    let dy;
    if (
      typeof event.movementX === "number" &&
      typeof event.movementY === "number" &&
      (event.movementX !== 0 || event.movementY !== 0)
    ) {
      dx = Math.round(event.movementX);
      dy = Math.round(event.movementY);
    } else if (
      lastClient &&
      typeof event.clientX === "number" &&
      typeof event.clientY === "number"
    ) {
      dx = Math.round(event.clientX - lastClient.x);
      dy = Math.round(event.clientY - lastClient.y);
    } else {
      dx = 0;
      dy = 0;
    }
    if (typeof event.clientX === "number") {
      lastClient = { x: event.clientX, y: event.clientY };
    }
    if (dx !== 0 || dy !== 0) {
      enqueue({ type: "MouseMotion", dx, dy, timeMs: eventTime(event) });
    }
    // Without the lock the engine also needs the place itself,
    // or its menu cursor drifts from the hidden pointer.
    const rect = canvas.getBoundingClientRect?.();
    if (
      !pointerLockHeld && overCanvas && rect?.width > 0 && rect.height > 0 &&
      typeof event.clientX === "number"
    ) {
      enqueue({
        type: "PointerAt",
        x: Math.round((event.clientX - rect.left) * (lastSize?.width ?? canvas.width) / rect.width),
        y: Math.round((event.clientY - rect.top) * (lastSize?.height ?? canvas.height) / rect.height),
        timeMs: eventTime(event),
      });
    }
  });
  listen(canvas, "mousedown", (event) => {
    const button = engineMouseButton(event.button);
    if (button === null) return;
    heldButtons.add(button);
    enqueue({
      type: "MouseButton",
      button,
      down: true,
      timeMs: eventTime(event),
    });
    event.preventDefault?.();
    try {
      canvas.focus?.();
    } catch {
      // Focus is a nicety; input already queued.
    }
    // A press is a user gesture: claim the pointer lock the
    // engine asked for (it grabs the mouse as windowed
    // ioquake3 does) and the browser refused to grant
    // outside one.
    if (pointerLockWanted && !pointerLockHeld &&
        typeof canvas.requestPointerLock === "function") {
      try {
        canvas.requestPointerLock()?.catch?.(() => {});
      } catch {
        // Refusal arrives as pointerlockerror.
      }
    }
  });
  listen(win, "mouseup", (event) => {
    const button = engineMouseButton(event.button);
    if (button === null || !heldButtons.has(button)) return;
    heldButtons.delete(button);
    enqueue({
      type: "MouseButton",
      button,
      down: false,
      timeMs: eventTime(event),
    });
  });
  listen(canvas, "contextmenu", (event) => event.preventDefault?.());

  let wheelRemainderX = 0;
  let wheelRemainderY = 0;
  listen(
    canvas,
    "wheel",
    (event) => {
      event.preventDefault?.();
      const x = wheelSteps(event.deltaX, event.deltaMode, wheelRemainderX);
      const y = wheelSteps(event.deltaY, event.deltaMode, wheelRemainderY);
      wheelRemainderX = x.remainder;
      wheelRemainderY = y.remainder;
      if (x.steps !== 0 || y.steps !== 0) {
        enqueue({
          type: "Wheel",
          dx: x.steps,
          // DOM deltaY positive is down; contract dy
          // positive is up, as SDL reported it.
          dy: -y.steps,
          timeMs: eventTime(event),
        });
      }
    },
    { passive: false },
  );

  // Focus and visibility. Blur releases held input so alt-tab
  // cannot leave a key stuck. Hidden time accumulates from
  // the visibility change and reports once, as hiddenMs on
  // the first drain after the tab returns; the clock itself
  // never freezes.
  let hiddenSince = null;
  let hiddenAccumMs = 0;
  listen(win, "focus", () => enqueue({ type: "Focus", focused: true }));
  listen(win, "blur", (event) => {
    releaseHeld(eventTime(event));
    enqueue({ type: "Focus", focused: false });
  });
  listen(doc, "visibilitychange", () => {
    const visible = !(doc.hidden ?? doc.visibilityState === "hidden");
    if (!visible) {
      if (hiddenSince === null) hiddenSince = nowMs();
      releaseHeld(nowMs());
    } else if (hiddenSince !== null) {
      hiddenAccumMs =
        (hiddenAccumMs + ((nowMs() - hiddenSince) >>> 0)) >>> 0;
      hiddenSince = null;
    }
    enqueue({ type: "Visibility", visible });
  });

  // Pointer lock and fullscreen outcomes. Engine state
  // reconciles from the change events, never from assuming
  // a request worked: a granted lock queues Granted, a user
  // Esc queues RevokedByUser, a refused request queues
  // Denied once (promise rejection and the error event can
  // both fire for one refusal), and a host without the API
  // queues Unsupported. A requested exit queues Granted,
  // because the engine asked for exactly that state.
  let pointerLockHeld = false;
  // The engine's last SetPointerLock: wanted locks the
  // browser refused (no user gesture yet) or the user left
  // with Esc are claimed again on the next canvas press.
  let pointerLockWanted = false;
  let pointerLockExpectExit = false;
  let pointerLockRefusalQueued = false;
  // The engine wants the lock (in a match, not a menu) and
  // does not have it. The system cursor then shows, over the
  // engine's SetCursor, so the player can see the mouse is free.
  let engineCursor = null;
  const mouseFree = () => pointerLockWanted && !pointerLockHeld &&
    typeof canvas.requestPointerLock === "function";
  function applyCursor() {
    if (!canvas.style || engineCursor === null) return;
    canvas.style.cursor = cursorCssFor(mouseFree() ? "Default" : engineCursor);
  }
  listen(doc, "pointerlockchange", () => {
    const locked = doc.pointerLockElement === canvas;
    const outcome = locked
      ? "Granted"
      : pointerLockExpectExit
        ? "Granted"
        : "RevokedByUser";
    pointerLockHeld = locked;
    pointerLockExpectExit = false;
    applyCursor();
    enqueue({ type: "PointerLockChanged", locked, outcome });
    // Lost in a match (the engine still wants it): the
    // browser's Escape, which the page never sees, or a focus
    // change. Send the Escape, so one press opens the menu.
    if (outcome === "RevokedByUser" && pointerLockWanted) {
      const timeMs = nowMs() >>> 0;
      for (const down of [true, false]) {
        enqueue({ type: "Key", key: 27, down, repeat: false, timeMs });
      }
    }
  });
  listen(doc, "pointerlockerror", () => {
    if (pointerLockRefusalQueued) return;
    pointerLockRefusalQueued = true;
    enqueue({
      type: "PointerLockChanged",
      locked: false,
      outcome: "Denied",
    });
  });

  let fullscreenHeld = false;
  let fullscreenExpectExit = false;
  let fullscreenRefusalQueued = false;
  listen(doc, "fullscreenchange", () => {
    const fullscreen = doc.fullscreenElement === canvas;
    const outcome = fullscreen
      ? "Granted"
      : fullscreenExpectExit
        ? "Granted"
        : "RevokedByUser";
    fullscreenHeld = fullscreen;
    fullscreenExpectExit = false;
    checkSize();
    enqueue({ type: "FullscreenChanged", fullscreen, outcome });
  });
  listen(doc, "fullscreenerror", () => {
    if (fullscreenRefusalQueued) return;
    fullscreenRefusalQueued = true;
    enqueue({
      type: "FullscreenChanged",
      fullscreen: false,
      outcome: "Denied",
    });
  });

  // Gamepads. Connect and disconnect are events; state is a
  // snapshot polled at drain time, latest per controller.
  // Browsers hide pads until a button press, so revealed
  // stays false until a connect event or a polled pad says
  // otherwise: false with no snapshots means unknown, not
  // absent.
  let gamepadsRevealed = false;
  listen(win, "gamepadconnected", (event) => {
    gamepadsRevealed = true;
    enqueue({
      type: "ControllerConnected",
      id: (event.gamepad?.index ?? 0) >>> 0,
    });
  });
  listen(win, "gamepaddisconnected", (event) => {
    enqueue({
      type: "ControllerDisconnected",
      id: (event.gamepad?.index ?? 0) >>> 0,
    });
  });
  function pollGamepads() {
    let pads = [];
    try {
      pads = [...(nav?.getGamepads?.() ?? [])];
    } catch {
      pads = [];
    }
    const snapshots = pads
      .filter((pad) => pad && pad.connected !== false)
      .map(gamepadSnapshot)
      .sort((a, b) => a.id - b.id);
    if (snapshots.length > 0) gamepadsRevealed = true;
    return snapshots;
  }

  // Drag and drop. Each file is accepted whole at or under
  // MAX_DROP_BYTES or rejected whole with the reason; an
  // oversized file is never read. Results queue in drop
  // order even though reads finish out of order. Directory
  // drops reject as Directory; the engine takes files, not
  // trees.
  async function handleDrop(event) {
    event.preventDefault?.();
    const transfer = event.dataTransfer;
    if (!transfer) return;
    const entries = [];
    const items = transfer.items ? [...transfer.items] : [];
    const fileItems = items.filter((item) => item.kind === "file");
    if (fileItems.length > 0) {
      for (const item of fileItems) {
        const entry = item.webkitGetAsEntry?.();
        if (entry?.isDirectory) {
          entries.push({
            type: "DropRejected",
            name: entry.name ?? "",
            sizeBytes: 0,
            reason: "Directory",
          });
        } else {
          const file = item.getAsFile?.();
          if (file) entries.push(file);
        }
      }
    } else {
      entries.push(...(transfer.files ?? []));
    }
    const results = await Promise.all(
      entries.map(async (entry) => {
        if (entry.type === "DropRejected") return entry;
        const name = entry.name ?? "";
        const sizeBytes = entry.size ?? 0;
        if (!dropAccepted(sizeBytes)) {
          return {
            type: "DropRejected",
            name,
            sizeBytes,
            reason: "TooLarge",
          };
        }
        try {
          const buffer = await entry.arrayBuffer();
          return { type: "DropFile", name, bytes: new Uint8Array(buffer) };
        } catch {
          return {
            type: "DropRejected",
            name,
            sizeBytes,
            reason: "Unreadable",
          };
        }
      }),
    );
    for (const result of results) enqueue(result);
  }
  listen(canvas, "dragenter", (event) => event.preventDefault?.());
  listen(canvas, "dragover", (event) => event.preventDefault?.());
  listen(canvas, "drop", (event) => {
    void handleDrop(event);
  });

  // Paste arrives as a gesture event with text attached;
  // reading the clipboard on request is the executor leg
  // below. Both queue values; neither is synchronous.
  listen(win, "paste", (event) => {
    const text = event.clipboardData?.getData?.("text");
    if (text) {
      event.preventDefault?.();
      enqueue({ type: "Paste", text });
    }
  });

  // Text input (IME and virtual keyboard). A hidden textarea
  // is the composition surface: SetTextInput focuses it at
  // the field rect so the candidate window lands near the
  // console or chat field, composition updates queue as
  // TextComposition, and committed text queues as Text. The
  // textarea value is cleared after every input so it never
  // accumulates a document the engine does not own. Input
  // events that duplicate a keydown Text (physical keyboard
  // into the focused textarea) are dropped; input with no
  // keydown behind it is the virtual keyboard and queues.
  let textElement = null;
  if (doc?.createElement) {
    try {
      textElement = doc.createElement("textarea");
      textElement.setAttribute?.("aria-hidden", "true");
      textElement.setAttribute?.("autocomplete", "off");
      textElement.setAttribute?.("autocapitalize", "off");
      Object.assign(textElement.style ?? {}, {
        position: "fixed",
        opacity: "0",
        pointerEvents: "none",
        left: "0px",
        top: "0px",
        width: "1px",
        height: "1px",
      });
      doc.body?.appendChild?.(textElement);
    } catch {
      textElement = null;
    }
  }
  if (textElement) {
    listen(textElement, "compositionstart", () => {
      composing = true;
    });
    listen(textElement, "compositionupdate", (event) => {
      const text = event.data ?? "";
      enqueue({
        type: "TextComposition",
        text,
        cursor: [...text].length,
      });
    });
    listen(textElement, "compositionend", (event) => {
      composing = false;
      const text = event.data ?? "";
      if (text) enqueue({ type: "Text", text, timeMs: eventTime(event) });
      enqueue({ type: "TextComposition", text: "", cursor: 0 });
      textElement.value = "";
    });
    listen(textElement, "input", (event) => {
      const text = event.data ?? "";
      textElement.value = "";
      if (composing || event.isComposing || !text) return;
      const duplicate =
        pendingKeyText &&
        pendingKeyText.text === text &&
        ((eventTime(event) - pendingKeyText.timeMs) >>> 0) < 100;
      pendingKeyText = null;
      if (!duplicate) {
        enqueue({ type: "Text", text, timeMs: eventTime(event) });
      }
    });
  }

  // GL context lifecycle. Creation is a request; the grant
  // is GlContextCreated with fresh capabilities, and the
  // same event is the restore signal after GlContextLost.
  // The contract has no creation-failure variant, so a
  // refused creation queues GlContextLost (no context
  // exists; GL imports must not be called) and the executor
  // resolves false. That gap is named here rather than
  // papered over with an invented variant.
  let gl = null;
  let glLost = false;
  const canvasIsOffscreen =
    typeof OffscreenCanvas === "function" && canvas instanceof OffscreenCanvas;
  listen(canvas, "webglcontextlost", (event) => {
    // preventDefault is what allows the browser to restore.
    event.preventDefault?.();
    glLost = true;
    enqueue({ type: "GlContextLost" });
  });
  listen(canvas, "webglcontextrestored", () => {
    glLost = false;
    if (gl) {
      enqueue({
        type: "GlContextCreated",
        capabilities: glCapabilitiesFromContext(gl),
        canvas: checkSize(),
      });
    }
  });

  function capabilities() {
    let rawPads = [];
    try {
      rawPads = [...(nav?.getGamepads?.() ?? [])];
    } catch {
      rawPads = [];
    }
    const detected = {
      pointerLock: typeof canvas.requestPointerLock === "function",
      fullscreen:
        typeof canvas.requestFullscreen === "function" &&
        doc?.fullscreenEnabled !== false,
      gamepad: typeof nav?.getGamepads === "function",
      rumble:
        rawPads.some((pad) => pad?.vibrationActuator) ||
        Boolean(
          globalThis.Gamepad?.prototype &&
            "vibrationActuator" in globalThis.Gamepad.prototype,
        ),
      glContext: typeof canvas.getContext === "function",
      audioOutput: typeof globalThis.AudioContext === "function",
      audioCapture:
        typeof nav?.mediaDevices?.getUserMedia === "function",
      clipboardRead: typeof nav?.clipboard?.readText === "function",
      clipboardWrite: typeof nav?.clipboard?.writeText === "function",
      dragDropFiles: true,
      persistentStorage: typeof nav?.storage?.getDirectory === "function",
      textInput: textElement !== null,
      windowTitle: Boolean(doc),
      cursorShape: Boolean(canvas.style),
    };
    return { ...detected, ...(options.capabilities ?? {}) };
  }

  /// One FrameInput-shaped value: queued events in arrival
  /// order (synthesized releases first), latest controller
  /// snapshots, hidden time since the last drain, and empty
  /// storage/random legs for the subsystems that own them.
  function drainFrame(now) {
    checkSize();
    const frameNow = Math.floor(now ?? nowMs()) >>> 0;
    const events = [];
    for (const key of [...evictedKeyReleases].sort((a, b) => a - b)) {
      events.push({
        type: "Key",
        key,
        down: false,
        repeat: false,
        timeMs: frameNow,
      });
    }
    evictedKeyReleases.clear();
    for (const button of [...evictedButtonReleases].sort((a, b) => a - b)) {
      events.push({
        type: "MouseButton",
        button,
        down: false,
        timeMs: frameNow,
      });
    }
    evictedButtonReleases.clear();
    events.push(...queue.splice(0));
    // Poll before reading gamepadsRevealed: a visible pad
    // reveals presence in this same frame.
    const controllers = pollGamepads();
    const frame = {
      nowMs: frameNow,
      hiddenMs: hiddenAccumMs,
      gamepadsRevealed,
      events,
      controllers,
      storage: storageCompletions.splice(0),
      storageProgress: [...storageProgress.values()],
      random: randomCompletions.splice(0),
    };
    hiddenAccumMs = 0;
    storageProgress.clear();
    return frame;
  }

  // Request executor. One HostRequest-shaped value in, a
  // promise for accepted-or-refused out; outcomes that the
  // contract models as events queue as events. Requests
  // owned by other legs (storage, random, audio, endpoints)
  // resolve false rather than pretending; an unknown type
  // throws, because that is a caller bug, not a capability.
  // Tuple variants carry their payload in a named field:
  // Fatal is { type: "Fatal", fault: { code, message } }.
  async function execute(request) {
    if (detached) return false;
    if (options.forward?.types.has(request?.type)) {
      options.forward.send(request);
      return true;
    }
    switch (request?.type) {
      case "Log":
        (options.onLog ?? ((text) => console.log(text)))(request.text);
        return true;
      case "Present":
        // Swap as Present: the step drew, the browser
        // composites. No SDL_GL_SwapWindow.
        presentCount++;
        // A worker's OffscreenCanvas context queues its GL
        // commands to another thread and nothing waits for
        // them. When frames cost more than the pace they are
        // issued at (large canvas, software rendering), the
        // queue grows and the canvas never reaches the
        // screen. Finishing the frame bounds it to one frame
        // in flight; the worker has nothing else to do while
        // it waits. A flush does not bound it.
        if (gl && !glLost && canvasIsOffscreen && typeof gl.finish === "function") {
          gl.finish();
        }
        options.onPresent?.();
        return true;
      case "MumbleValues":
        mumbleOffer.offer(request.values);
        return true;
      case "Gamma":
        // Gamma final pass values from the composed
        // renderer; the pass itself draws over the scene
        // texture at Present in the flip page. Recorded
        // here so embedders and tests see settlement.
        gammaValues = {
          exponent: request.exponent,
          intensity: request.intensity,
          enabled: request.enabled,
        };
        options.onGamma?.(gammaValues);
        return true;
      case "Fatal":
        options.onFatal?.(request.fault);
        return true;
      case "Exit":
        options.onExit?.();
        return true;
      case "SetWindowTitle":
        if (!doc) return false;
        doc.title = request.title;
        return true;
      case "SetCursor":
        if (!canvas.style) return false;
        engineCursor = request.cursor;
        applyCursor();
        return true;
      case "SetTextInput": {
        if (!textElement) return false;
        if (request.enabled) {
          if (request.rect) {
            const scale = (lastSize?.scaleMilli ?? 1000) / 1000;
            Object.assign(textElement.style, {
              left: `${Math.round(request.rect.x / scale)}px`,
              top: `${Math.round(request.rect.y / scale)}px`,
              width: `${Math.max(1, Math.round(request.rect.width / scale))}px`,
              height: `${Math.max(1, Math.round(request.rect.height / scale))}px`,
            });
          }
          textElement.focus?.();
        } else {
          composing = false;
          textElement.value = "";
          textElement.blur?.();
        }
        return true;
      }
      case "SetPointerLock": {
        pointerLockWanted = request.locked;
        applyCursor();
        if (!request.locked) {
          if (!pointerLockHeld) return true;
          pointerLockExpectExit = true;
          doc?.exitPointerLock?.();
          return true;
        }
        if (pointerLockHeld) return true;
        // Outside a user gesture the browser refuses: hold
        // the want for the next canvas press instead.
        if (nav?.userActivation && !nav.userActivation.isActive) return true;
        if (typeof canvas.requestPointerLock !== "function") {
          enqueue({
            type: "PointerLockChanged",
            locked: false,
            outcome: "Unsupported",
          });
          return false;
        }
        pointerLockRefusalQueued = false;
        try {
          await canvas.requestPointerLock();
          return true;
        } catch {
          if (!pointerLockRefusalQueued) {
            pointerLockRefusalQueued = true;
            enqueue({
              type: "PointerLockChanged",
              locked: false,
              outcome: "Denied",
            });
          }
          return false;
        }
      }
      case "SetFullscreen": {
        if (!request.fullscreen) {
          if (!fullscreenHeld) return true;
          fullscreenExpectExit = true;
          try {
            await doc?.exitFullscreen?.();
          } catch {
            fullscreenExpectExit = false;
            return false;
          }
          return true;
        }
        if (fullscreenHeld) return true;
        if (
          typeof canvas.requestFullscreen !== "function" ||
          doc?.fullscreenEnabled === false
        ) {
          enqueue({
            type: "FullscreenChanged",
            fullscreen: false,
            outcome: "Unsupported",
          });
          return false;
        }
        fullscreenRefusalQueued = false;
        try {
          await canvas.requestFullscreen();
          return true;
        } catch {
          if (!fullscreenRefusalQueued) {
            fullscreenRefusalQueued = true;
            enqueue({
              type: "FullscreenChanged",
              fullscreen: false,
              outcome: "Denied",
            });
          }
          return false;
        }
      }
      case "Rumble": {
        let pads = [];
        try {
          pads = [...(nav?.getGamepads?.() ?? [])];
        } catch {
          pads = [];
        }
        const pad = pads.find(
          (candidate) => candidate && candidate.index === request.controller,
        );
        const actuator = pad?.vibrationActuator;
        if (!actuator?.playEffect) return false;
        try {
          await actuator.playEffect("dual-rumble", {
            duration: request.durationMs,
            startDelay: 0,
            strongMagnitude: clampUnit(request.strong / 65535),
            weakMagnitude: clampUnit(request.weak / 65535),
          });
          return true;
        } catch {
          return false;
        }
      }
      case "WriteClipboard": {
        if (typeof nav?.clipboard?.writeText !== "function") return false;
        try {
          await nav.clipboard.writeText(request.text);
          return true;
        } catch {
          return false;
        }
      }
      case "ReadClipboard": {
        if (typeof nav?.clipboard?.readText !== "function") {
          enqueue({
            type: "ClipboardRead",
            id: request.id,
            result: { ok: false, error: "Unsupported" },
          });
          return false;
        }
        try {
          const text = await nav.clipboard.readText();
          enqueue({
            type: "ClipboardRead",
            id: request.id,
            result: text
              ? { ok: true, text }
              : { ok: false, error: "Empty" },
          });
          return true;
        } catch {
          enqueue({
            type: "ClipboardRead",
            id: request.id,
            result: { ok: false, error: "Denied" },
          });
          return false;
        }
      }
      case "CreateGlContext": {
        const attributes = request.attributes ?? {};
        if (gl && glLost) return false;
        if (!gl) {
          if (typeof canvas.getContext !== "function") {
            enqueue({ type: "GlContextLost" });
            return false;
          }
          const powerPreference = {
            Default: "default",
            LowPower: "low-power",
            HighPerformance: "high-performance",
          }[attributes.powerPreference ?? "Default"];
          gl = canvas.getContext("webgl2", {
            alpha: Boolean(attributes.alpha),
            depth: (attributes.depthBits ?? 24) > 0,
            stencil: (attributes.stencilBits ?? 0) > 0,
            antialias: Boolean(attributes.antialias),
            preserveDrawingBuffer: Boolean(
              attributes.preserveDrawingBuffer,
            ),
            powerPreference,
            failIfMajorPerformanceCaveat: false,
          });
          if (!gl) {
            enqueue({ type: "GlContextLost" });
            return false;
          }
          glLost = false;
        }
        enqueue({
          type: "GlContextCreated",
          capabilities: glCapabilitiesFromContext(gl),
          canvas: checkSize(),
        });
        return true;
      }
      case "Storage": {
        if (!storageHost) return false;
        // Accepted up front; the completion queues for the
        // next drain, progress keeps latest per id.
        void storageHost
          .execute(request.request, (progress) =>
            storageProgress.set(progress.id, progress),
          )
          .then((completion) => storageCompletions.push(completion));
        return true;
      }
      case "CancelStorage":
        return storageHost?.cancel(request.id) ?? false;
      case "Random": {
        const bytes = new Uint8Array(request.len ?? 0);
        if (options.randomFill) options.randomFill(bytes);
        else if (globalThis.crypto?.getRandomValues) {
          // getRandomValues caps at 65536 bytes per call.
          for (let at = 0; at < bytes.length; at += 65536) {
            globalThis.crypto.getRandomValues(bytes.subarray(at, at + 65536));
          }
        } else return false;
        randomCompletions.push({ id: request.id, bytes });
        return true;
      }
      case "OpenAudioOutput": {
        if (audioOut) return true;
        try {
          audioOut = options.audioOutput
            ? await options.audioOutput(request.config)
            : await openAudioOutput({
                sampleRate: request.config?.sampleRate ?? 48000,
                channels: request.config?.channels ?? 2,
              });
        } catch {
          enqueue({ type: "AudioOutputClosed", outcome: "Denied" });
          return false;
        }
        lastUnderruns = audioOut.underruns?.() ?? 0;
        enqueue({
          type: "AudioOutputOpened",
          config: {
            sampleRate: audioOut.sampleRate ?? request.config?.sampleRate ?? 48000,
            channels: audioOut.channels ?? request.config?.channels ?? 2,
          },
          latencyMs: Math.round((audioOut.latencySeconds?.() ?? 0) * 1000),
        });
        return true;
      }
      case "SubmitAudio": {
        if (!audioOut) return false;
        const samples = request.samples ?? [];
        const floats = new Float32Array(samples.length);
        for (let i = 0; i < samples.length; i++) floats[i] = samples[i] / 32768;
        audioOut.submit(floats, request.ringFrame);
        const underruns = audioOut.underruns?.() ?? lastUnderruns;
        if (underruns > lastUnderruns) {
          enqueue({
            type: "AudioOutputUnderrun",
            framesMissing: underruns - lastUnderruns,
          });
          lastUnderruns = underruns;
        }
        options.onDmaPosition?.(audioOut.dmaPosition?.());
        return true;
      }
      case "CloseAudioOutput": {
        if (!audioOut) return true;
        const closing = audioOut;
        audioOut = null;
        await closing.close?.();
        enqueue({ type: "AudioOutputClosed", outcome: "Granted" });
        return true;
      }
      case "SetAudioCapture": {
        if (!request.enabled) {
          if (!audioCapture) return true;
          const closing = audioCapture;
          audioCapture = null;
          await closing.close?.();
          enqueue({ type: "AudioCaptureEnded", outcome: "Granted" });
          return true;
        }
        if (audioCapture) return true;
        const onArrival = (arrival) => {
          const floats = arrival.samples ?? [];
          const samples = new Int16Array(floats.length);
          for (let i = 0; i < floats.length; i++) {
            samples[i] = Math.max(
              -32768,
              Math.min(32767, Math.round(floats[i] * 32768)),
            );
          }
          enqueue({
            type: "AudioCaptureFrames",
            samples: [...samples],
            sampleRate: arrival.sampleRate ?? 48000,
            channels: 1,
            timeMs: nowMs(),
          });
        };
        try {
          audioCapture = options.audioCapture
            ? await options.audioCapture({ onArrival })
            : await openAudioCapture({ onArrival });
        } catch {
          enqueue({ type: "AudioCaptureEnded", outcome: "Denied" });
          return false;
        }
        enqueue({
          type: "AudioCaptureStarted",
          sampleRate: audioCapture.sampleRate ?? 48000,
          channels: 1,
        });
        return true;
      }
      case "CloseEndpoint": {
        if (typeof options.onCloseEndpoint !== "function") return false;
        const accepted = await options.onCloseEndpoint(request.endpoint);
        if (accepted === false) return false;
        enqueue({
          type: "EndpointStateChanged",
          endpoint: request.endpoint,
          display: "",
          state: "Closed",
        });
        return true;
      }
      default:
        throw new TypeError(
          `attachBrowserHost: unknown request type ${request?.type}`,
        );
    }
  }

  async function executeRequests(requests) {
    const results = [];
    for (const request of requests) {
      results.push(await execute(request));
    }
    return results;
  }

  function detach() {
    if (detached) return;
    detached = true;
    for (const [target, type, handler, listenerOptions] of listeners) {
      target.removeEventListener?.(type, handler, listenerOptions);
    }
    listeners.length = 0;
    resizeObserver?.disconnect?.();
    dprQuery?.removeEventListener?.("change", onDprChange);
    if (pointerLockHeld) {
      pointerLockHeld = false;
      doc?.exitPointerLock?.();
    }
    if (fullscreenHeld) {
      fullscreenHeld = false;
      void doc?.exitFullscreen?.();
    }
    if (textElement) {
      textElement.blur?.();
      if (textElement.remove) textElement.remove();
      else doc?.body?.removeChild?.(textElement);
      textElement = null;
    }
    void audioOut?.close?.();
    audioOut = null;
    void audioCapture?.close?.();
    audioCapture = null;
    queue.length = 0;
    heldKeys.clear();
    heldButtons.clear();
    evictedKeyReleases.clear();
    evictedButtonReleases.clear();
  }

  return {
    capabilities,
    drainFrame,
    execute,
    executeRequests,
    queue: enqueue,
    dropped: () => droppedCount,
    pending: () => queue.length,
    size: () => lastSize,
    gl: () => gl,
    storage: storageHost,
    glImports: (memory) => createGlImportModule({ getGl: () => gl, memory }),
    presentCount: () => presentCount,
    gammaValues: () => gammaValues,
    audioOutput: () => audioOut,
    audioCapture: () => audioCapture,
    mumble: mumbleOffer,
    detach,
  };
}

// Wire codec for FrameInput and HostRequest across the JS
// boundary (composition slice). Mirrors
// rust/host-web/src/wire.rs exactly: little-endian,
// tag-prefixed, length-prefixed strings and bytes, magic
// IDT3 plus version. Tags are append-only. Unknown tags
// throw, because silently dropping a host event is how
// input sticks.
const WIRE_VERSION = 1;

class WireWriter {
  constructor() { this.chunks = []; this.len = 0; }
  raw(bytes) { this.chunks.push(bytes); this.len += bytes.length; }
  u8(v) { this.raw(Uint8Array.of(v & 0xff)); }
  bool(v) { this.u8(v ? 1 : 0); }
  num(v, bytes, view) {
    const buf = new ArrayBuffer(bytes);
    view(new DataView(buf), v);
    this.raw(new Uint8Array(buf));
  }
  u16(v) { this.num(v, 2, (d, x) => d.setUint16(0, x, true)); }
  i16(v) { this.num(v, 2, (d, x) => d.setInt16(0, x, true)); }
  u32(v) { this.num(v >>> 0, 4, (d, x) => d.setUint32(0, x, true)); }
  i32(v) { this.num(v | 0, 4, (d, x) => d.setInt32(0, x, true)); }
  u64(v) {
    const buf = new ArrayBuffer(8);
    new DataView(buf).setBigUint64(0, BigInt(v), true);
    this.raw(new Uint8Array(buf));
  }
  f32(v) { this.num(v, 4, (d, x) => d.setFloat32(0, x, true)); }
  bytes(v) {
    const b = v instanceof Uint8Array ? v : Uint8Array.from(v ?? []);
    this.u32(b.length); this.raw(b);
  }
  text(v) { this.bytes(new TextEncoder().encode(v ?? "")); }
  count(n) { this.u32(n); }
  finish() {
    const out = new Uint8Array(5 + this.len);
    out.set([0x49, 0x44, 0x54, 0x33, WIRE_VERSION], 0);
    let at = 5;
    for (const chunk of this.chunks) { out.set(chunk, at); at += chunk.length; }
    return out;
  }
}

class WireReader {
  constructor(bytes) {
    if (bytes.length < 5 || bytes[0] !== 0x49 || bytes[1] !== 0x44 ||
        bytes[2] !== 0x54 || bytes[3] !== 0x33) {
      throw new Error("wire: bad magic");
    }
    if (bytes[4] !== WIRE_VERSION) throw new Error(`wire: bad version ${bytes[4]}`);
    this.data = bytes;
    this.view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    this.at = 5;
  }
  need(n) {
    if (this.at + n > this.data.length) throw new Error("wire: truncated");
  }
  u8() { this.need(1); return this.data[this.at++]; }
  bool() { return this.u8() !== 0; }
  u16() { this.need(2); const v = this.view.getUint16(this.at, true); this.at += 2; return v; }
  i16() { this.need(2); const v = this.view.getInt16(this.at, true); this.at += 2; return v; }
  u32() { this.need(4); const v = this.view.getUint32(this.at, true); this.at += 4; return v; }
  i32() { this.need(4); const v = this.view.getInt32(this.at, true); this.at += 4; return v; }
  u64() {
    this.need(8);
    const v = this.view.getBigUint64(this.at, true);
    this.at += 8;
    return Number(v);
  }
  f32() { this.need(4); const v = this.view.getFloat32(this.at, true); this.at += 4; return v; }
  bytes() {
    const len = this.u32();
    this.need(len);
    const out = this.data.slice(this.at, this.at + len);
    this.at += len;
    return out;
  }
  text() { return new TextDecoder().decode(this.bytes()); }
  count() { return this.u32(); }
  finish() {
    if (this.at !== this.data.length) throw new Error("wire: trailing bytes");
  }
}

const OUTCOME_TAGS = { Granted: 0, Denied: 1, RevokedByUser: 2, Unsupported: 3 };

function writeCanvas(w, c) {
  w.u32(c?.width ?? 0); w.u32(c?.height ?? 0); w.u32(c?.scaleMilli ?? 1000);
}

function writeEvent(w, event) {
  switch (event.type) {
    case "Resize": w.u8(0); writeCanvas(w, event.size ?? event.canvas); break;
    case "Focus": w.u8(1); w.bool(event.focused); break;
    case "Visibility": w.u8(2); w.bool(event.visible); break;
    case "Key":
      w.u8(3); w.u16(event.key); w.bool(event.down); w.bool(event.repeat);
      w.u32(event.timeMs ?? 0); break;
    case "Text": w.u8(4); w.text(event.text); w.u32(event.timeMs ?? 0); break;
    case "MouseMotion":
      w.u8(5); w.i32(event.dx); w.i32(event.dy); w.u32(event.timeMs ?? 0); break;
    case "PointerAt":
      w.u8(27); w.i32(event.x); w.i32(event.y); w.u32(event.timeMs ?? 0); break;
    case "MouseButton":
      w.u8(6); w.u8(event.button); w.bool(event.down); w.u32(event.timeMs ?? 0); break;
    case "Wheel":
      w.u8(7); w.i32(event.dx ?? 0); w.i32(event.dy ?? 0); w.u32(event.timeMs ?? 0); break;
    case "ControllerConnected": w.u8(8); w.u32(event.id); break;
    case "ControllerDisconnected": w.u8(9); w.u32(event.id); break;
    case "DropFile": w.u8(10); w.text(event.name); w.bytes(event.bytes); break;
    case "Paste": w.u8(11); w.text(event.text); break;
    case "ClipboardRead": {
      w.u8(12); w.u64(event.id);
      if (event.result?.ok) { w.u8(0); w.text(event.result.text); }
      else w.u8(1 + { Denied: 0, Unsupported: 1, Empty: 2 }[event.result?.error ?? "Denied"]);
      break;
    }
    case "DropRejected":
      w.u8(13); w.text(event.name); w.u64(event.sizeBytes ?? 0);
      w.u8({ TooLarge: 0, Directory: 1, Unreadable: 2 }[event.reason ?? "TooLarge"]);
      break;
    case "TextComposition": w.u8(14); w.text(event.text); w.u32(event.cursor ?? 0); break;
    case "PointerLockChanged":
      w.u8(15); w.bool(event.locked); w.u8(OUTCOME_TAGS[event.outcome ?? "Granted"]); break;
    case "FullscreenChanged":
      w.u8(16); w.bool(event.fullscreen); w.u8(OUTCOME_TAGS[event.outcome ?? "Granted"]); break;
    case "GlContextCreated": {
      const c = event.capabilities ?? {};
      w.u8(17);
      w.u8(c.versionMajor ?? 3); w.u8(c.versionMinor ?? 0);
      w.u32(c.maxTextureSize ?? 0); w.u32(c.maxTextureUnits ?? 0);
      w.bool(c.anisotropicFiltering); w.bool(c.floatColorBuffer); w.bool(c.depthTexture);
      const ext = c.extensions ?? [];
      w.count(ext.length);
      for (const name of ext) w.text(name);
      writeCanvas(w, event.canvas);
      break;
    }
    case "GlContextLost": w.u8(18); break;
    case "AudioOutputOpened":
      w.u8(19); w.u32(event.config?.sampleRate ?? 48000);
      w.u8(event.config?.channels ?? 2); w.u32(event.latencyMs ?? 0); break;
    case "AudioOutputUnderrun": w.u8(20); w.u32(event.framesMissing ?? 0); break;
    case "AudioOutputClosed":
      w.u8(21); w.u8(OUTCOME_TAGS[event.outcome ?? "Granted"]); break;
    case "AudioCaptureStarted":
      w.u8(22); w.u32(event.sampleRate ?? 48000); w.u8(event.channels ?? 1); break;
    case "AudioCaptureFrames": {
      const samples = event.samples ?? [];
      w.u8(23); w.count(samples.length);
      for (const s of samples) w.i16(s);
      w.u32(event.sampleRate ?? 48000); w.u8(event.channels ?? 1);
      w.u32(event.timeMs ?? 0); break;
    }
    case "AudioCaptureEnded":
      w.u8(24); w.u8(OUTCOME_TAGS[event.outcome ?? "Granted"]); break;
    case "StoragePersistence":
      w.u8(25); w.bool(event.persistent); w.u64(event.usageBytes ?? 0);
      if (event.quotaBytes != null) { w.bool(true); w.u64(event.quotaBytes); }
      else w.bool(false);
      break;
    case "EndpointStateChanged":
      w.u8(26); w.u64(event.endpoint); w.text(event.display ?? "");
      w.u8({ Connecting: 0, Open: 1, Closed: 2, Failed: 3 }[event.state ?? "Open"]);
      break;
    default:
      throw new TypeError(`encodeFrameInput: unknown event type ${event.type}`);
  }
}

function writeStorageValue(w, value) {
  if (value?.type === "Pack") {
    w.u8(5); w.u32(value.handle); w.u64(value.sizeBytes); w.bool(Boolean(value.persisted));
  } else if (value?.bytes !== undefined || value instanceof Uint8Array) {
    w.u8(0); w.bytes(value.bytes ?? value);
  } else if (Array.isArray(value?.names)) {
    w.u8(1); w.count(value.names.length);
    for (const name of value.names) w.text(name);
  } else if (value && "persisted" in value && value.usageBytes === undefined) {
    w.u8(2); w.bool(value.persisted);
  } else if (value && value.usageBytes !== undefined) {
    w.u8(3); w.u64(value.usageBytes);
    if (value.quotaBytes != null) { w.bool(true); w.u64(value.quotaBytes); }
    else w.bool(false);
    w.bool(value.persistent);
  } else {
    w.u8(4);
  }
}

function writeStorageError(w, error) {
  const name = typeof error === "string" ? error : error?.error ?? error?.kind ?? "Failed";
  switch (name) {
    case "NotFound": w.u8(0); break;
    case "Denied": w.u8(1); break;
    case "Unavailable": w.u8(2); break;
    case "QuotaExceeded":
      w.u8(3); w.u64(error.neededBytes ?? 0);
      if (error.availableBytes != null) { w.bool(true); w.u64(error.availableBytes); }
      else w.bool(false);
      break;
    case "Network": w.u8(4); break;
    case "HttpStatus": w.u8(5); w.u16(error.status ?? error.httpStatus ?? 0); break;
    case "Cancelled": w.u8(6); break;
    case "TooLarge": w.u8(7); break;
    default: w.u8(8); w.text(error?.message ?? String(name)); break;
  }
}

/// Encode one FrameInput-shaped value (attachBrowserHost
/// drainFrame shape) for idt3_queue_frame.
export function encodeFrameInput(frame) {
  const w = new WireWriter();
  w.u32(frame.nowMs ?? 0);
  w.u32(frame.hiddenMs ?? 0);
  w.bool(frame.gamepadsRevealed);
  const events = frame.events ?? [];
  w.count(events.length);
  for (const event of events) writeEvent(w, event);
  const controllers = frame.controllers ?? [];
  w.count(controllers.length);
  for (const c of controllers) {
    w.u32(c.id ?? 0); w.bool(c.connected);
    w.u8(c.mapping === "NonStandard" || c.mapping === 1 ? 1 : 0);
    w.u8(c.buttonCount ?? 17); w.u8(c.axisCount ?? 4); w.u32(c.buttons ?? 0);
    for (let i = 0; i < 4; i++) w.i16(c.axes?.[i] ?? 0);
    for (let i = 0; i < 2; i++) w.u16(c.triggers?.[i] ?? 0);
  }
  const storage = frame.storage ?? [];
  w.count(storage.length);
  for (const completion of storage) {
    w.u64(completion.id);
    if (completion.result?.ok) {
      w.bool(true); writeStorageValue(w, completion.result.value);
    } else {
      w.bool(false); writeStorageError(w, completion.result);
    }
  }
  const progress = frame.storageProgress ?? [];
  w.count(progress.length);
  for (const p of progress) {
    w.u64(p.id); w.u64(p.receivedBytes ?? 0);
    if (p.totalBytes != null) { w.bool(true); w.u64(p.totalBytes); }
    else w.bool(false);
  }
  const random = frame.random ?? [];
  w.count(random.length);
  for (const r of random) { w.u64(r.id); w.bytes(r.bytes); }
  return w.finish();
}

function readStorageRequest(r) {
  const id = r.u64();
  const kind = ["Fetch", "Read", "Write", "Append", "Flush", "Delete", "List", "Quota", "ReleasePack"][r.u8()];
  const cls = ["PackCache", "UserState"][r.u8()];
  const durability = ["BestEffort", "Flush"][r.u8()];
  const path = r.text();
  const bytes = r.bytes();
  const checksum = r.bool() ? r.text() : null;
  return { id, kind, class: cls, durability, path, bytes, checksum };
}

/// Decode host requests encoded by idt3_take_requests into
/// the attachBrowserHost execute shape.
export function decodeHostRequests(bytes) {
  const r = new WireReader(bytes);
  const n = r.count();
  const requests = [];
  for (let i = 0; i < n; i++) {
    const tag = r.u8();
    switch (tag) {
      case 0: requests.push({ type: "Log", text: r.text() }); break;
      case 1: requests.push({ type: "Storage", request: readStorageRequest(r) }); break;
      case 2: requests.push({ type: "SetPointerLock", locked: r.bool() }); break;
      case 3: requests.push({ type: "SetFullscreen", fullscreen: r.bool() }); break;
      case 4:
        requests.push({
          type: "Rumble", controller: r.u32(), strong: r.u16(),
          weak: r.u16(), durationMs: r.u32(),
        }); break;
      case 5: requests.push({ type: "WriteClipboard", text: r.text() }); break;
      case 6: requests.push({ type: "ReadClipboard", id: r.u64() }); break;
      case 7: requests.push({ type: "CancelStorage", id: r.u64() }); break;
      case 8: requests.push({ type: "Random", id: r.u64(), len: r.u32() }); break;
      case 9: {
        const alpha = r.bool(); const depthBits = r.u8(); const stencilBits = r.u8();
        const antialias = r.bool(); const preserveDrawingBuffer = r.bool();
        const powerPreference = ["Default", "LowPower", "HighPerformance"][r.u8()];
        requests.push({
          type: "CreateGlContext",
          attributes: { alpha, depthBits, stencilBits, antialias, preserveDrawingBuffer, powerPreference },
        }); break;
      }
      case 10:
        requests.push({
          type: "OpenAudioOutput",
          config: { sampleRate: r.u32(), channels: r.u8() },
        }); break;
      case 11: {
        const ringFrame = r.u32();
        const count = r.count();
        const samples = new Int16Array(count);
        for (let j = 0; j < count; j++) samples[j] = r.i16();
        requests.push({ type: "SubmitAudio", ringFrame, samples }); break;
      }
      case 12: requests.push({ type: "CloseAudioOutput" }); break;
      case 13: requests.push({ type: "SetAudioCapture", enabled: r.bool() }); break;
      case 14: requests.push({ type: "SetWindowTitle", title: r.text() }); break;
      case 15:
        requests.push({
          type: "SetCursor",
          cursor: ["Default", "Pointer", "Text", "Crosshair", "None"][r.u8()],
        }); break;
      case 16: {
        const enabled = r.bool();
        const rect = r.bool()
          ? { x: r.i32(), y: r.i32(), width: r.u32(), height: r.u32() }
          : null;
        requests.push({ type: "SetTextInput", enabled, rect }); break;
      }
      case 17: requests.push({ type: "CloseEndpoint", endpoint: r.u64() }); break;
      case 18: {
        const version = r.u32();
        const vec = () => [r.f32(), r.f32(), r.f32()];
        const values = {
          version,
          avatarPosition: vec(), avatarFront: vec(), avatarTop: vec(),
          cameraPosition: vec(), cameraFront: vec(), cameraTop: vec(),
          suppressVoipCapture: r.bool(),
        };
        requests.push({ type: "MumbleValues", values }); break;
      }
      case 19:
        requests.push({
          type: "Gamma", exponent: r.f32(), intensity: r.f32(), enabled: r.bool(),
        }); break;
      case 20: requests.push({ type: "Present" }); break;
      case 21: {
        const code = ["EngineError", "OutOfMemory", "HostUnavailable", "BadContent"][r.u8()];
        requests.push({ type: "Fatal", fault: { code, message: r.text() } }); break;
      }
      case 22: requests.push({ type: "Exit" }); break;
      default: throw new Error(`decodeHostRequests: unknown tag ${tag}`);
    }
  }
  r.finish();
  return requests;
}
