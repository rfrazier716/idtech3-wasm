// differential.mjs MODULE [--mutants]
// Runs synthetic guests on the C reference and on Rust, side by side, and
// compares result or error, traps, and all of guest memory.
// --mutants: gives Rust a guest with one opcode exchanged, for every opcode,
// and fails unless each exchange is noticed.
import {C, GuestError, RUST, host} from "./lib.mjs";

const h = await host(process.argv[2]);
const OPS = ("UNDEF IGNORE BREAK ENTER LEAVE CALL PUSH POP CONST LOCAL JUMP EQ NE LTI LEI GTI GEI LTU LEU GTU GEU " +
  "EQF NEF LTF LEF GTF GEF LOAD1 LOAD2 LOAD4 STORE1 STORE2 STORE4 ARG BLOCK_COPY SEX8 SEX16 NEGI ADD SUB DIVI DIVU " +
  "MODI MODU MULI MULU BAND BOR BXOR BCOM LSH RSHI RSHU NEGF ADDF SUBF DIVF MULF CVIF CVFI").split(" ");
const OP = Object.fromEntries(OPS.map((n, i) => [n, i]));
const SIZE = 0x20000, FRAME = 64;
const hasWord = (op) => ["ENTER", "LEAVE", "CONST", "LOCAL", "BLOCK_COPY"].includes(op) || (OP[op] >= OP.EQ && OP[op] <= OP.GEF);

// code: list of [name, operand]; header fields can be overridden
function qvm(code, header = {}) {
  const bytes = [];
  for (const [op, operand] of code) {
    bytes.push(typeof op === "number" ? op : OP[op]);
    if (op === "ARG") bytes.push(operand);
    else if (hasWord(op)) bytes.push(...new Uint8Array(new Int32Array([operand]).buffer));
  }
  const data = Uint8Array.from({length: 1024}, (_, i) => (i * 167 + 13) & 255);
  const f = {count: code.length, codeLength: bytes.length, ...header};
  const head = new Int32Array([0x12721444, f.count, 32, f.codeLength, 32 + bytes.length, data.length, 0, SIZE - data.length]);
  return Buffer.concat([new Uint8Array(head.buffer), new Uint8Array(bytes), data]);
}
const arg = (i) => [["LOCAL", FRAME + 8 + 4 * i], ["LOAD4"]];
const fn = (...body) => [["ENTER", FRAME], ...body.flat(), ["LEAVE", FRAME]];

function outcome(impl, file, args, onTrap) {
  const traps = [];
  h.m.onTrap = (_, at) => {
    traps.push([...h.m.HEAP32.slice(at, at + 4)]);
    return onTrap ? onTrap(impl, traps.length) : traps.length * 1000 + 7;
  };
  let result;
  try { h.load(impl, file); } catch (e) {
    if (e instanceof GuestError) return "refused";
    throw e;
  }
  try { result = h.call(impl, args); } catch (e) {
    if (!(e instanceof GuestError)) throw e;
    result = e.message;
  }
  return JSON.stringify([result, traps]);
}
let cases = 0, failures = 0;
const agree = (file, args, rustFile = file, onTrap) => {
  const c = outcome(C, file, args, onTrap), r = outcome(RUST, rustFile, args, onTrap);
  return [c === r && (c === "refused" || h.sameMemory()), c, r];
};
function same(what, file, args = [], onTrap) {
  cases++;
  const [ok, c, r] = agree(file, args, file, onTrap);
  if (!ok && ++failures <= 20) console.log(`DIFFERS ${what} ${JSON.stringify(args)}: C ${c}, Rust ${r}, same memory: ${h.sameMemory()}`);
  return c;
}
// Where C has undefined behaviour or runs off its tables, only Rust runs.
function rustOnly(what, file, args, expected) {
  cases++;
  const r = outcome(RUST, file, args);
  if (r !== expected && ++failures <= 20) console.log(`WRONG ${what}: ${r}, expected ${expected}`);
}

const f32 = (x) => new Int32Array(new Float32Array([x]).buffer)[0];
const INTS = [0, 1, -1, 2, 3, 7, -7, 31, 32, 33, 127, 128, 255, 256, 32767, 32768, 65535, 65536, 0x7fffffff, -0x80000000, 0x12345678];
const FLOATS = [0, -0, 0.5, -0.5, 1.5, 2.5, -2.5, 0.49999997, 1, -1, 3.7, -3.7, 8388607.5, -8388607.5, 8388608, 8388609, 16777217,
  2147483520, 2147483648, -2147483648, 4e9, -4e9, 1e-40, 1e38, Infinity, -Infinity, NaN].map(f32);
const range = (a, b) => OPS.slice(OP[a], OP[b] + 1);
const binary = [...range("ADD", "BXOR"), ...range("LSH", "RSHU")];
const programs = new Map();           // opcode -> [program, argument lists]
const pairs = (xs) => xs.flatMap((a) => xs.map((b) => [a, b]));
for (const op of binary) programs.set(op, [fn(arg(0), arg(1), [[op]]), pairs(INTS)]);
for (const op of range("ADDF", "MULF")) programs.set(op, [fn(arg(0), arg(1), [[op]]), pairs(FLOATS)]);
for (const op of ["SEX8", "SEX16", "NEGI", "BCOM", "CVIF"]) programs.set(op, [fn(arg(0), [[op]]), INTS.map((a) => [a])]);
for (const op of ["NEGF", "CVFI"]) programs.set(op, [fn(arg(0), [[op]]), [...FLOATS, ...INTS].map((a) => [a])]);
for (const op of range("EQ", "GEF")) {
  const body = [...arg(0), ...arg(1)];
  const taken = 1 + body.length + 3;
  programs.set(op, [[["ENTER", FRAME], ...body, [op, taken], ["CONST", 0], ["LEAVE", FRAME], ["CONST", 1], ["LEAVE", FRAME]],
    pairs(OP[op] >= OP.EQF ? FLOATS : INTS)]);
}
const ADDRESSES = [0, 1, 2, 3, 5, 1020, SIZE - 1, SIZE - 2, SIZE - 4, SIZE + 8, -1, -0x80000000].map((a) => [a, 0x89abcdef | 0]);
for (const op of range("LOAD1", "LOAD4")) programs.set(op, [fn(arg(0), [[op]]), ADDRESSES]);
for (const op of range("STORE1", "STORE4"))
  programs.set(op, [fn([["CONST", 5]], arg(0), arg(1), [[op]]), ADDRESSES.filter(([a]) => a >= 0 && a < 2000)]);
programs.set("ARG", [fn(arg(0), [["ARG", 8]], arg(1), [["ARG", 252]], [["CONST", 3]]), [[1, 2], [-1, 99]]]);
programs.set("CALL", [[["ENTER", FRAME], ...arg(0), ["ARG", 8], ["CONST", 10], ["CALL"], ["CONST", 1], ["ADD"], ["LEAVE", FRAME],
  ["IGNORE"], ...fn([["LOCAL", FRAME + 8], ["LOAD4"], ["CONST", 5], ["MULI"]])], [[6], [-3]]]);
programs.set("JUMP", [[["ENTER", FRAME], ["CONST", 5], ["JUMP"], ["CONST", 1], ["LEAVE", FRAME], ["CONST", 2], ["LEAVE", FRAME]], [[]]]);
programs.set("PUSH", [fn([["PUSH"], ["POP"], ["CONST", 4]]), [[]]]);
programs.set("POP", [fn([["CONST", 4], ["CONST", 5], ["POP"]]), [[]]]);
programs.set("CONST", [fn([["CONST", 0x01020304]]), [[]]]);
programs.set("LOCAL", [fn([["LOCAL", 12]]), [[]]]);
programs.set("UNDEF", [fn([["CONST", 4], ["UNDEF"], ["IGNORE"], ["BREAK"]]), [[]]]);
programs.set("ENTER", [fn([["CONST", 9]]), [[]]]);

for (const [op, [code, argLists]] of programs) for (const args of argLists) same(op, qvm(code), args);
for (const n of [0, 1, 4, 64, 1000])
  for (const [to, from] of [[2048, 0], [2048, 2048], [SIZE - n, 0], [0, SIZE - n], [SIZE - n - 1, 0], [SIZE, 0], [-1, 0], [0, -4]])
    // Copies that would overwrite the live frame are left out.
    if (to < 4096 || to >= SIZE - n - 1) same("BLOCK_COPY", qvm(fn([["CONST", 7]], arg(0), arg(1), [["BLOCK_COPY", n]])), [to, from]);
// A trap, its arguments, its result, and a return address left in memory.
same("trap", qvm(fn([["CONST", 11], ["ARG", 8], ["CONST", 12], ["ARG", 12], ["CONST", -43], ["CALL"], ["CONST", -1], ["CALL"], ["ADD"]])));
const FAULTS = [
  ["division", fn([["CONST", 1], ["CONST", 0], ["DIVU"]]), "VM division by zero in OP_DIVU"],
  ["call target", fn([["CONST", 999], ["CALL"]]), "VM program counter out of range in OP_CALL"],
  ["jump target", fn([["CONST", 999], ["JUMP"]]), "VM program counter out of range in OP_JUMP"],
  ["negative jump", fn([["CONST", -1], ["JUMP"]]), "VM program counter out of range in OP_JUMP"],
  ["return address", fn([["LOCAL", FRAME], ["CONST", 0x7000000], ["STORE4"], ["CONST", 1]]), "VM program counter out of range in OP_LEAVE"],
  ["no result", fn([]), "Interpreter error: opStack[0] = DEADBEEF, opStackOfs = 0"],
  ["two results", fn([["CONST", 1], ["CONST", 2]]), "Interpreter error: opStack[0] = DEADBEEF, opStackOfs = 2"],
];
for (const [what, code, expected] of FAULTS) {
  const c = same(what, qvm(code));
  if (c !== JSON.stringify([expected, []])) { failures++; console.log(`WRONG ${what}: C says ${c}`); }
}
same("branch target", qvm(fn([["CONST", 1], ["CONST", 1], ["EQ", 999], ["CONST", 1]])));
rustOnly("branch one past the end", qvm(fn([["CONST", 1], ["CONST", 1], ["EQ", 6], ["CONST", 1]])), [], "refused");
rustOnly("unknown opcode", qvm([["ENTER", FRAME], [60], ["LEAVE", FRAME]]), [], "refused");
rustOnly("more instructions than code", qvm(fn([["CONST", 1]]), {count: 1 << 28}), [], "refused");
rustOnly("code longer than the file", qvm(fn([["CONST", 1]]), {codeLength: 1 << 28}), [], "refused");
rustOnly("running off the end", qvm([["ENTER", FRAME], ["CONST", 1]]), [], JSON.stringify(["VM pc out of range", []]));
rustOnly("program stack", qvm([["ENTER", 0x100000], ["CONST", 0], ["CALL"]]), [], JSON.stringify(["VM program stack out of range", []]));

// Traps that call back into the same guest, and errors that abandon them.
// vmMain(n) traps with its argument and returns 10 * result + n.
const nested = qvm(fn(arg(0), [["ARG", 8], ["CONST", -8], ["CALL"], ["CONST", 10], ["MULI"]], arg(0), [["ADD"]]));
const depth3 = (impl, n) => (n < 4 ? h.call(impl, [n]) : 5);
const deep = JSON.parse(same("nested calls", nested, [0], depth3));
if (deep[1].length !== 4) {          // four activations, one inside the other
  failures++; console.log(`WRONG nested calls: ${JSON.stringify(deep)}`);
}
cases++;
const abandoned = [C, RUST].map((impl) => {
  const log = [outcome(impl, nested, [0], (i, n) => { if (n === 3) h.m.onError("dropped"); return h.call(i, [n]); })];
  log.push(h.m._h_call_level(impl));
  h.m._h_after_error();
  log.push(h.m._h_call_level(impl));
  h.m.onTrap = () => 4;
  for (let i = 0; i < 3; i++) log.push(h.call(impl, [i]));
  return JSON.stringify(log);
});
if (abandoned[0] !== abandoned[1] || !abandoned[0].endsWith(",3,0,40,41,42]") || !abandoned[0].includes("dropped") || !h.sameMemory()) {
  failures++; console.log(`DIFFERS after an abandoned call: ${abandoned}`);
}

// Random straight-line code over a tracked stack height.
let state = 1337;
const random = (n) => { state = (Math.imul(state, 1103515245) + 12345) >>> 0; return (state >>> 8) % n; };
const pick = (xs) => xs[random(xs.length)];
for (let i = 0; i < 400; i++) {
  const body = [];
  let height = 0;
  for (let n = 0; n < 80; n++) {
    if (height < 2 || random(3) === 0) { body.push(random(2) ? ["CONST", random(4) ? random(0x7fffffff) - 0x40000000 : pick(INTS)] : ["LOCAL", random(120) * 4]); height++; }
    else switch (random(4)) {
      case 0: body.push([pick(binary.filter((o) => !/DIV|MOD/.test(o)))]); height--; break;
      case 1: body.push([pick(["SEX8", "SEX16", "NEGI", "BCOM", "LOAD1", "LOAD2", "LOAD4", "CVIF"])]); break;
      case 2: body.push(["ARG", 8 + 4 * random(12)]); height--; break;
      case 3: {
        const at = random(0x7000);    // below the program stack
        body.push(["CONST", 0x7fff], ["BAND"], ["CONST", at], ["BXOR"], [pick(["LOAD1", "LOAD2", "LOAD4"])],
          ["CONST", at], ["CONST", random(0x7fffffff)], [pick(["STORE1", "STORE2", "STORE4"])]);
      }
    }
  }
  while (height-- > 1) body.push([pick(["BXOR", "ADD", "SUB"])]);
  same(`random ${i}`, qvm(fn(body)), [random(1 << 30), random(1 << 30)]);
}

if (process.argv.includes("--mutants")) {
  const kind = (op) => (op === "ARG" ? "byte" : OP[op] >= OP.EQ && OP[op] <= OP.GEF ? "branch" : hasWord(op) ? "word" : "none");
  // MULI and MULU are the same operation on the low 32 bits.
  const swap = (op) => ({MULU: "ADD", MULI: "ADD", ENTER: "LEAVE", CALL: "POP", JUMP: "POP", UNDEF: "NEGI", PUSH: "IGNORE", POP: "IGNORE"})[op]
    ?? OPS.find((o) => o !== op && OP[o] > OP.BREAK && kind(o) === kind(op) && !["ENTER", "LEAVE", "CALL", "JUMP", "PUSH"].includes(o));
  const missed = [];
  for (const [op, [code, argLists]] of programs) {
    const mutant = code.map(([o, x]) => (o === op ? (op === "ARG" ? ["ARG", x ^ 4] : [swap(op), x]) : [o, x]));
    if (argLists.every((args) => agree(qvm(code), args, qvm(mutant))[0])) missed.push(op);
  }
  console.log(`mutants: ${programs.size - missed.length} of ${programs.size} noticed${missed.length ? ", MISSED " + missed : ""}`);
  if (missed.length) process.exit(1);
}
console.log(`differential: ${cases} cases, ${failures} failures`);
process.exit(failures ? 1 : 0);
