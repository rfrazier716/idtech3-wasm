// SPIKE (#168 slice 0): throwaway. Slice 3 replaces or deletes this.
// Dedicated worker: OffscreenCanvas WebGL2 + OPFS sync access handle + rAF.
const results = { webgl: null, opfs: null, raf: null };
let gl, canvas;

// Deterministic frame: scissored solid rectangles, no shaders needed.
function draw(frame) {
  const w = canvas.width, h = canvas.height;
  gl.disable(gl.SCISSOR_TEST);
  gl.clearColor(0, 0, 1, 1); // blue background
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.enable(gl.SCISSOR_TEST);
  gl.scissor(0, 0, w >> 1, h >> 1); // bottom-left red
  gl.clearColor(1, 0, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.scissor(w >> 1, h >> 1, w >> 1, h >> 1); // top-right green
  gl.clearColor(0, 1, 0, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  // frame-dependent strip (bottom-right) so presentation of new frames is visible
  gl.scissor(w >> 1, 0, w >> 1, h >> 1);
  gl.clearColor((frame % 2), 1 - (frame % 2), 1, 1);
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.disable(gl.SCISSOR_TEST);
}

function px(x, y) {
  const b = new Uint8Array(4);
  gl.readPixels(x, y, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, b);
  return Array.from(b);
}

function testWebgl() {
  try {
    gl = canvas.getContext("webgl2", { preserveDrawingBuffer: false });
    if (!gl) throw new Error("getContext('webgl2') returned null");
    draw(0);
    const w = canvas.width, h = canvas.height;
    const got = {
      bottomLeft: px(w >> 2, h >> 2),
      topRight: px(3 * w >> 2, 3 * h >> 2),
      topLeft: px(w >> 2, 3 * h >> 2),
      bottomRight: px(3 * w >> 2, h >> 2),
    };
    const want = {
      bottomLeft: [255, 0, 0, 255], topRight: [0, 255, 0, 255],
      topLeft: [0, 0, 255, 255], bottomRight: [0, 255, 255, 255],
    };
    // frame 0: strip colour is (0,1,1)
    const pass = Object.keys(want).every(k => want[k].every((v, i) => v === got[k][i]));
    results.webgl = {
      pass, got, want,
      renderer: (() => { const e = gl.getExtension("WEBGL_debug_renderer_info");
        return e ? gl.getParameter(e.UNMASKED_RENDERER_WEBGL) : gl.getParameter(gl.RENDERER); })(),
      version: gl.getParameter(gl.VERSION),
    };
  } catch (e) { results.webgl = { pass: false, error: String(e) }; }
}

async function testOpfs() {
  try {
    const root = await navigator.storage.getDirectory();
    const fh = await root.getFileHandle("spike.bin", { create: true });
    const ah = await fh.createSyncAccessHandle();
    const N = 1 << 20;
    const data = new Uint8Array(N);
    for (let i = 0; i < N; i++) data[i] = (i * 31 + (i >> 8)) & 255;
    ah.truncate(0);
    const wrote = ah.write(data, { at: 0 });
    ah.flush();
    const size = ah.getSize();
    // Read directly into a wasm-memory-shaped buffer (a view into a WebAssembly.Memory).
    const mem = new WebAssembly.Memory({ initial: 32 });
    const view = new Uint8Array(mem.buffer);
    const ranges = [[0, 16], [12345, 4096], [N - 100, 100], [65536, 65536]];
    const checks = [];
    for (const [off, len] of ranges) {
      const dst = view.subarray(4096, 4096 + len);
      const n = ah.read(dst, { at: off });
      let ok = n === len;
      for (let i = 0; ok && i < len; i++) if (dst[i] !== data[off + i]) ok = false;
      checks.push({ off, len, read: n, ok });
    }
    ah.close();
    await root.removeEntry("spike.bin");
    results.opfs = { pass: wrote === N && size === N && checks.every(c => c.ok), wrote, size, checks };
  } catch (e) { results.opfs = { pass: false, error: String(e) }; }
}

function startLoop() {
  let frames = 0;
  const hasRaf = typeof self.requestAnimationFrame === "function";
  const step = () => {
    draw(frames++);
    if (frames === 30) {
      results.raf = { pass: true, kind: hasRaf ? "requestAnimationFrame" : "setTimeout(16)", frames };
      self.postMessage({ type: "raf30", results });
    }
    // Keep animating so the screenshot sees a live canvas.
    hasRaf ? self.requestAnimationFrame(step) : setTimeout(step, 16);
  };
  hasRaf ? self.requestAnimationFrame(step) : setTimeout(step, 16);
}

self.onmessage = async (ev) => {
  canvas = ev.data.canvas;
  testWebgl();
  await testOpfs();
  if (results.webgl.pass) startLoop();
  else self.postMessage({ type: "raf30", results });
};
