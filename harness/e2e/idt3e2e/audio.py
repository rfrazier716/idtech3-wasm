"""What the shipped build actually plays.

A page script tees whatever connects to the speakers into a
recorder, so the product runs unmodified and the verdict is on
the samples a player would hear. A known game sound is then
searched for with a normalized matched filter: the best score
says how faithfully it was played, its position how late.

The recorder, the input stamps and the output share the
AudioContext's sample clock. Device latency after the context is
not measured: it is not the application's."""

from __future__ import annotations

import array
import base64
import cmath
import io
import wave
import zipfile
from pathlib import Path

TAP = """(() => {
  const connect = AudioNode.prototype.connect;
  const tap = window.__tap = { chunks: [], moves: [], ctx: null };
  const recorder = `registerProcessor("idt3-tap", class extends AudioWorkletProcessor {
    constructor() { super(); this.buf = new Float32Array(4096); this.at = 0; }
    process(inputs) {
      const input = inputs[0][0];
      if (!this.at) this.start = currentFrame;
      if (input) this.buf.set(input, this.at);
      else this.buf.fill(0, this.at, this.at + 128);
      this.at += 128;
      if (this.at === this.buf.length) {
        this.port.postMessage({ start: this.start, data: this.buf.slice() });
        this.at = 0;
      }
      return true;
    }
  });`;
  AudioNode.prototype.connect = function (to, ...rest) {
    if (to instanceof AudioDestinationNode && !tap.ctx) {
      const ctx = tap.ctx = this.context;
      const source = this;
      const url = URL.createObjectURL(new Blob([recorder], { type: "text/javascript" }));
      ctx.audioWorklet.addModule(url).then(() => {
        const node = new AudioWorkletNode(ctx, "idt3-tap");
        node.port.onmessage = (e) => tap.chunks.push(e.data);
        connect.call(source, node);
        connect.call(node, ctx.destination);  // silent; keeps it pulled
      });
    }
    return connect.call(this, to, ...rest);
  };
  addEventListener("mousemove", () => {
    if (tap.ctx) tap.moves.push(Math.round(tap.ctx.currentTime * tap.ctx.sampleRate));
  }, true);
})()"""

TAKE = """(from) => {
  const { chunks, ctx } = window.__tap;
  const want = chunks.filter((c) => c.start + c.data.length > from);
  if (!want.length) return null;
  const start = want[0].start;
  const last = want[want.length - 1];
  const all = new Float32Array(last.start + last.data.length - start);
  for (const c of want) all.set(c.data, c.start - start);
  const bytes = new Uint8Array(all.buffer);
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000)
    text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return { start, rate: ctx.sampleRate, data: btoa(text) };
}"""


class Recording:
    def __init__(self, page):
        self.page = page

    @classmethod
    def attach(cls, player) -> "Recording":
        """Install the tee and load the page again under it."""
        player.page.add_init_script(TAP)
        player.page.reload()
        del player.logs[:]
        return cls(player.page)

    def running(self) -> bool:
        return self.page.evaluate(
            "() => window.__tap.ctx?.state === 'running'"
            " && window.__tap.chunks.length > 0")

    def last_move(self) -> int:
        """The context frame of the latest mouse move."""
        return self.page.evaluate("() => window.__tap.moves.at(-1)")

    def rate(self) -> int:
        return self.page.evaluate("() => window.__tap.ctx.sampleRate")

    def samples(self, start: int, length: int) -> list[float]:
        """Left channel from context frame `start`."""
        got = self.page.evaluate(TAKE, start)
        out = [0.0] * length
        if got:
            data = array.array("f", base64.b64decode(got["data"]))
            skip = start - got["start"]
            for i in range(max(0, -skip), min(length, len(data) - skip)):
                out[i] = data[i + skip]
        return out


def load_sound(packs: Path, names: list[str], sound: str,
               rate: int) -> list[float]:
    """A sound as the engine resamples it: nearest earlier sample,
    from the last pack that has it."""
    for name in reversed(names):
        if not (packs / name).is_file():
            continue
        with zipfile.ZipFile(packs / name) as pack:
            if sound not in pack.namelist():
                continue
            with wave.open(io.BytesIO(pack.read(sound))) as w:
                width, channels = w.getsampwidth(), w.getnchannels()
                source, raw = w.getframerate(), w.readframes(w.getnframes())
        if width == 2:
            values = [v / 32768 for v in array.array("h", raw)[::channels]]
        else:
            values = [(v - 128) / 128 for v in raw[::channels]]
        return [values[i * source // rate]
                for i in range(len(values) * rate // source)]
    raise FileNotFoundError(f"{sound} is in no pack under {packs}")


def _fft(a: list[complex], sign: int) -> None:
    n = len(a)
    j = 0
    for i in range(1, n):
        bit = n >> 1
        while j & bit:
            j ^= bit
            bit >>= 1
        j |= bit
        if i < j:
            a[i], a[j] = a[j], a[i]
    size = 2
    while size <= n:
        half = size // 2
        step = cmath.exp(sign * 2j * cmath.pi / size)
        twiddle = [1 + 0j]
        for _ in range(half - 1):
            twiddle.append(twiddle[-1] * step)
        for top in range(0, n, size):
            for k in range(half):
                even = a[top + k]
                odd = a[top + k + half] * twiddle[k]
                a[top + k] = even + odd
                a[top + k + half] = even - odd
        size *= 2


def find(heard: list[float], sound: list[float]) -> tuple[float, int]:
    """(score, offset) of the closest copy of `sound` in `heard`.
    1.0 is a sample-exact copy at any volume."""
    n = 1
    while n < len(heard) + len(sound):
        n *= 2
    a = [complex(v) for v in heard] + [0j] * (n - len(heard))
    b = [complex(v) for v in sound] + [0j] * (n - len(sound))
    _fft(a, -1)
    _fft(b, -1)
    product = [x * y.conjugate() for x, y in zip(a, b)]
    _fft(product, 1)
    energy = sum(v * v for v in sound)
    totals = [0.0]
    for v in heard:
        totals.append(totals[-1] + v * v)
    best, where = 0.0, 0
    for at in range(len(heard) - len(sound) + 1):
        window = totals[at + len(sound)] - totals[at]
        if window > 1e-4 * energy:
            score = product[at].real / n / (window * energy) ** 0.5
            if score > best:
                best, where = score, at
    return best, where
