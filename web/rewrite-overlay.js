// Rewrite-share overlay (issue #5, draft).
//
// Shows what share of frame time the Rust rewrite serves, from the binder
// counters in binder/src/stats.rs: exact per-seam call counts, sampled
// per-seam time (1 in 16 calls), outermost-crossing time as the headline
// numerator, and accumulated Com_Frame CPU time (after pacing) as the
// denominator. The remainder is engine C, Emscripten platform code, JS,
// and GPU wait inside the frame; there is no exact C call count to divide
// by, so call share is reported as seam calls/s, not a percentage.
//
// Enable with ?rewriteOverlay=1|2|3 (ticker, per-seam panel, sparkline),
// or window.rewriteOverlay(n) in the console. window.rewriteDump() prints
// the per-seam table. Default off; counters run regardless (an increment
// per seam crossing) so enabling mid-session still has history.
(() => {
  const params = new URLSearchParams(window.location.search);
  let mode = parseInt(params.get('rewriteOverlay') || '0', 10) || 0;

  const el = document.createElement('div');
  el.style.cssText = [
    'position:fixed', 'top:10px', 'right:10px', 'z-index:9999',
    'font:12px/1.5 ui-monospace,Menlo,Consolas,monospace',
    'color:#e8e8e8', 'background:rgba(10,12,14,.82)',
    'border:1px solid rgba(255,255,255,.18)', 'border-radius:6px',
    'padding:8px 10px', 'white-space:pre', 'pointer-events:none',
    'min-width:230px',
  ].join(';');
  el.style.display = 'none';
  document.body.appendChild(el);

  let mod = null;
  // Rolling window: sampled time on a 1ms-granularity clock is far too
  // noisy at 1s; diff against the snapshot ~5s ago instead.
  const WINDOW_MS = 5000;
  let snaps = [];       // {at, stats, frameMs, engineFrames, raf}
  let history = [];     // rust time-share % per second, for the sparkline
  let frames = 0;       // rAF count since last tick, for FPS
  requestAnimationFrame(function count() {
    frames++;
    requestAnimationFrame(count);
  });

  function readStats() {
    const json = mod.UTF8ToString(mod._rewrite_stats_json());
    return {
      stats: JSON.parse(json),
      frameMs: mod._rewrite_frame_ms(),
      engineFrames: mod._rewrite_frames(),
    };
  }

  // Estimated ms for `count` calls, scaling the window's sampled time
  // by count/samples. Below the sample floor the estimate is 0: a rare
  // seam sampled once crossing a 1ms clock tick would otherwise
  // estimate tens of ms, and rare seams do not move the headline.
  const MIN_SAMPLES = 8;
  function estimate(count, samples, sampledMs) {
    return samples >= MIN_SAMPLES ? count * (sampledMs / samples) : 0;
  }

  function diffRows(now, before) {
    const prevByName = new Map((before?.stats.seams || []).map(
      ([name, count, samples, ms, oCount, oSamples, oMs]) =>
        [name, {count, samples, ms, oCount, oSamples, oMs}]));
    const rows = [];
    for (const [name, count, samples, ms, oCount, oSamples, oMs]
         of now.stats.seams) {
      const p = prevByName.get(name) ||
        {count: 0, samples: 0, ms: 0, oCount: 0, oSamples: 0, oMs: 0};
      const dCount = count - p.count;
      if (dCount <= 0) continue;
      rows.push({
        name: name.replace(/^idt3_rs_/, ''),
        calls: dCount,
        estMs: estimate(dCount, samples - p.samples, ms - p.ms),
        outerEstMs: estimate(oCount - p.oCount,
                             oSamples - p.oSamples, oMs - p.oMs),
      });
    }
    rows.sort((a, b) => b.estMs - a.estMs);
    return rows;
  }

  function snapshot() {
    const now = readStats();
    const at = performance.now();
    snaps.push({at, raf: frames, ...now});
    while (snaps.length > 2 && at - snaps[1].at >= WINDOW_MS) snaps.shift();
    const base = snaps[0];
    const dt = (at - base.at) / 1000;
    const rows = dt > 0 ? diffRows(now, base) : [];
    const rustMs = rows.reduce((sum, r) => sum + r.outerEstMs, 0);
    const frameMs = now.frameMs - base.frameMs;
    const engineFrames = now.engineFrames - base.engineFrames;
    const seamCalls = rows.reduce((sum, r) => sum + r.calls, 0);
    return {
      dt, rows, rustMs, frameMs, engineFrames, seamCalls,
      fps: dt > 0 ? (frames - base.raf) / dt : 0,
      rustPct: frameMs > 0 ? Math.min(100, 100 * rustMs / frameMs) : 0,
    };
  }

  function bar(pct) {
    const filled = Math.round(pct / 5);
    return '█'.repeat(filled) + '░'.repeat(20 - filled);
  }

  function render(s) {
    if (mode === 0) {
      el.style.display = 'none';
      return;
    }
    el.style.display = 'block';
    const head =
      `fps ${s.fps.toFixed(0)}   seam calls/s ${Math.round(s.seamCalls / s.dt).toLocaleString()}\n` +
      `rust time ${s.rustPct.toFixed(1)}%  c/emscripten ${(100 - s.rustPct).toFixed(1)}%\n` +
      `${bar(s.rustPct)}`;
    if (mode === 1) {
      el.textContent = head;
    } else if (mode === 2) {
      const perFrame = s.engineFrames > 0 ? 1 / s.engineFrames : 0;
      const lines = s.rows.slice(0, 12).map(r =>
        `${r.name.padEnd(28)} ${(r.estMs * perFrame).toFixed(3).padStart(7)} ms/f` +
        ` ${Math.round(r.calls / s.dt).toLocaleString().padStart(9)}/s`);
      const rest = s.rows.slice(12);
      if (rest.length) {
        const ms = rest.reduce((sum, r) => sum + r.estMs, 0);
        const calls = rest.reduce((sum, r) => sum + r.calls, 0);
        lines.push(`${`(${rest.length} more seams)`.padEnd(28)} ` +
          `${(ms * perFrame).toFixed(3).padStart(7)} ms/f ` +
          `${Math.round(calls / s.dt).toLocaleString().padStart(9)}/s`);
      }
      el.textContent = head + '\n' + lines.join('\n') +
        '\ninclusive sampled time; nested seams double-count';
    } else if (mode === 3) {
      history.push(s.rustPct);
      if (history.length > 90) history.shift();
      const blocks = '▁▂▃▄▅▆▇█';
      const max = Math.max(10, ...history);
      const spark = history.map(v =>
        blocks[Math.min(7, Math.floor(8 * v / max))]).join('');
      const avg = history.reduce((a, b) => a + b, 0) / history.length;
      el.textContent = head +
        `\nrust time share, last ${history.length}s (avg ${avg.toFixed(1)}%)\n${spark}`;
    }
  }

  window.rewriteOverlay = (n) => { mode = n | 0; };
  window.rewriteDump = () => {
    if (!mod) return 'engine not ready';
    const s = snapshot();
    const lines = s.rows.map(r =>
      `${r.name}\t${Math.round(r.calls / s.dt)}/s\t${r.estMs.toFixed(2)}ms est`);
    const text = `rust ${s.rustPct.toFixed(1)}% of frame CPU, ` +
      `${Math.round(s.seamCalls / s.dt)} seam calls/s\n` + lines.join('\n');
    console.log(text);
    return text;
  };

  (async () => {
    while (!window.__q3module) {
      await new Promise(r => setTimeout(r, 100));
    }
    mod = await window.__q3module;
    snapshot();  // baseline; first render is one interval later
    setInterval(() => render(snapshot()), 1000);
  })();
})();
