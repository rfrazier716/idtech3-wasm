// Runs guests on either implementation inside the test module.
import {readFileSync} from "node:fs";
import {pathToFileURL} from "node:url";
import {resolve} from "node:path";

export const C = 0, RUST = 1, STUB = 2;
export const NAME = ["C", "Rust", "stub"];
export class GuestError extends Error {}

export async function host(modulePath) {
  const create = (await import(pathToFileURL(resolve(modulePath)))).default;
  const m = await create();
  m.onError = (text) => { throw new GuestError(text); };
  const guarded = (f) => {            // an exception skips C's stack cleanup
    const sp = m.stackSave();
    try { return f(); } catch (e) { m.stackRestore(sp); throw e; }
  };
  return {
    m,
    load(impl, file, restart = 0) {
      const p = m._malloc(file.length);
      m.HEAPU8.set(file, p);
      try { return guarded(() => m._h_load(impl, p, file.length, restart)); }
      finally { m._free(p); }
    },
    call(impl, args) {
      const p = m._malloc(52);
      for (let i = 0; i < 13; i++) m.HEAP32[(p >> 2) + i] = args[i] ?? 0;
      try { return guarded(() => m._h_call(impl, p)); }
      finally { m._free(p); }
    },
    sameMemory: () => m._h_same_memory(C, RUST) === 1,
    hash: (impl) => m.UTF8ToString(m._h_hash(impl)),
  };
}

export const readJsonl = (path) =>
  readFileSync(path, "utf8").trimEnd().split("\n").map((l) => JSON.parse(l));
