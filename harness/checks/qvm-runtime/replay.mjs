// replay.mjs MODULE QVM TRANSCRIPT IMPL [--corrupt]
// Replays a trap transcript into one implementation: the recorded trap
// results and guest memory writes go in; every trap number, argument, return
// value, nesting level and the final memory must come out as recorded.
import {readFileSync} from "node:fs";
import {NAME, host, readJsonl} from "./lib.mjs";

const [modulePath, qvmPath, transcript, implArg, flag] = process.argv.slice(2);
const impl = Number(implArg);
const h = await host(modulePath);
const qvm = readFileSync(qvmPath);
const events = readJsonl(transcript);
if (flag === "--corrupt") {           // one wrong trap argument in the middle
  const traps = events.filter((e) => e.t === "trap" && e.args.length);
  traps[traps.length >> 1].args[0] ^= 1;
}

let at = 0, base = 0, traps = 0, nested = 0, checked = 0;
const fail = (why) => {
  console.log(`${NAME[impl]}: event ${at + 1}: ${why}; recorded ${JSON.stringify(events[at])?.slice(0, 200)}`);
  process.exit(1);
};
const write = (spans) => {
  for (const [offset, hex] of spans ?? []) h.m.HEAPU8.set(Buffer.from(hex, "hex"), base + offset);
};
const enter = () => {
  const e = events[at++];
  const value = h.call(impl, [e.call, ...e.args]);
  const r = events[at];
  if (r?.t !== "ret" || r.d !== e.d || r.val !== value) fail(`returned ${value}`);
  at++;
};
h.m.onTrap = (_, args) => {
  const e = events[at], words = h.m.HEAP32;
  if (e?.t !== "trap" && e?.t !== "trap_call") fail(`trap ${words[args]}`);
  if (e.id !== words[args]) fail(`trap ${words[args]}`);
  e.args.forEach((a, i) => { if (a !== words[args + 1 + i]) fail(`argument ${i} is ${words[args + 1 + i]}`); });
  traps++;
  write(e.w);
  at++;
  if (e.t === "trap") return e.ret;
  nested++;
  while (events[at].t === "enter") enter();
  const r = events[at];
  if (r.t !== "trap_ret") fail("nested call did not end");
  write(r.w);
  at++;
  return r.ret;
};

const start = process.hrtime.bigint();
while (at < events.length) {
  const e = events[at];
  if (e.t === "load") {
    base = h.load(impl, qvm, e.restart);
    if (h.hash(impl) !== e.memHash) fail("memory after load differs");
    at++;
  } else if (e.t === "host_write") { write(e.w); at++; }
  else if (e.t === "enter") enter();
  else if (e.t === "summary") {
    if (h.hash(impl) !== e.memHash) fail(`final memory hash is ${h.hash(impl)}`);
    checked++; at++;
  } else if (e.t === "meta" || e.t === "free") at++;
  else fail("unexpected event");
}
if (!checked || !traps) fail("transcript is empty or has no final memory hash");
const ms = Number(process.hrtime.bigint() - start) / 1e6;
console.log(`${NAME[impl]}: ${traps} traps, ${nested} with nested calls, final memory identical, ${ms.toFixed(0)} ms`);
