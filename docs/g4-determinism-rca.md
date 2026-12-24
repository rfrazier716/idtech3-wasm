# G4: same-seed determinism failure, root cause and fix

Status: fixed on branch `g4-determinism-rca`, based on
`server-cutover-campaign` at `972af1b`. Not merged; the campaign
branch is untouched. Ryan asked for this RCA on 2026-12-24; it ran
parallel to M3.12/M3.13 and does not gate that merge.

## Summary

Two independent uninitialized-memory leaks, both upstream ioquake3
behavior, neither caused by the server campaign:

1. `VM_Call` read twelve varargs no matter how many the caller
   passed, and the QVM interpreter wrote all thirteen words
   (callnum plus twelve) into the guest stack. The unused slots held
   host stack garbage, including real-time values, so whole-guest
   memory differed run to run while every semantic field matched.
2. `MSG_WriteBits` counts one trailing byte that no write touches
   when a bitstream ends byte-aligned. That byte went out as
   whatever the caller's stack buffer held, so the last byte of
   some snapshot packets differed run to run.

Both are fixed by writing zero where the value was undefined. No
defined behavior changes: guests only ever had a contract for the
export's own arguments, and receivers never read the trailing byte.

## Reproduction

Flag-off build of `972af1b` in an isolated clone
(`~/workspace/idtech3-g4-rca` on the GCP host):

```sh
source ~/.emsdk/emsdk_env.sh && ./tools/build.sh
.venv/bin/python harness/checks/bot-match/check.py
```

Result before the fix: `same seed twice: DIFFERENT`, first
difference at line 114, the tick-20 snapshot. `gameMemory` differed
at all 120 snapshots, `cgameMemory` was identical, `packets`
differed on 8 of 2400 ticks with equal byte counts, every other
ledger field was identical, and the golden matched. That is the M2
audit signature exactly.

One caution from the investigation: the campaign worktree's `dist/`
at clone time was the M3.11 Rust-server flag-on build. Its two
ledgers were byte-identical (but the golden mismatched and `move`
events were absent, as expected for that build). The flag-on path
happens not to leak through this call site; the C path does. Anyone
reproducing G4 must build flag-off, which is also the product
default at the base commit.

## Evidence

Temporary instrumentation in `sv_harness.c` (branch-local, reverted
before the fix commit) dumped the full 2 MiB game guest memory at
ticks 1, 2, 3, 5, 10, 15, 19, 20, 100, and 2400, the cgame guest at
tick 20, and every loopback packet with its ledger tick. Two
same-seed 2400-tick runs diffed as follows.

Guest memory: tick 1 identical. From tick 2 on, exactly two words
differed, both at the top of the guest stack:

| Offset | Run 1 (tick 20) | Run 2 (tick 20) | What it is |
|---|---|---|---|
| `0x1fffd8` | 187000 | 810000 | `arg2` of the `GAME_RUN_FRAME` frame |
| `0x1fffec` | 2430 | 2435 | `arg7` of the same frame |

The frame layout is `Activation::enter` in `rust/qvm`: program
stack at `0x1fffc4` holds the return-to-host marker (`-1`), then a
zero word, then thirteen argument words from `0x1fffcc`. In the
dump, `0x1fffcc` is 8 (`GAME_RUN_FRAME`) and `0x1fffd0` is 1400
(`sv.time`, the one real argument). Everything after that is the
unused slots. Their values track real elapsed time: the `arg7`
word grows by roughly the wall-clock milliseconds between ticks
(375 at tick 2, 2430 at tick 20, 43191 at tick 2400, against a
48-second run), and the `arg2` word is always a multiple of 1000
below 1,000,000, wrapping as the other advances, the shape of a
microsecond field from a millisecond-resolution clock. Which host
locals exactly they alias was not pinned down and does not matter:
they are words the caller never passed.

`VM_Call` in `engine/code/qcommon/vm.c` read
`MAX_VMMAIN_ARGS - 1` (12) varargs unconditionally in both the DLL
and interpreter paths, although callers pass only the export's own
arguments (`VM_Call(gvm, GAME_RUN_FRAME, sv.time)` passes one).
Reading varargs that were not passed is undefined behavior in C;
in the Wasm build it reads the caller's frame. The transcript code
already knew the per-export arity and zeroed the tail when
recording, which is why transcript runs would not have shown this.

Packets: 4801 packets per run, 8 differing, each exactly one byte,
always the last byte of a server-to-client snapshot packet, always
the same length. In `MSG_WriteBits`, `msg->cursize` is
`(msg->bit >> 3) + 1`. When the bitstream ends byte-aligned, that
counts one byte past the last written bit. `Huff_putBit` zeroes a
byte when its first bit is written, so a partial final byte is
clean; the aligned case's extra byte is never touched and carried
the snapshot stack buffer's previous contents
(`SV_SendClientSnapshot`'s `msg_buf`). It only differed when that
leftover happened to differ, hence about 8 ticks in 2400 rather
than every aligned packet.

The cgame guest was byte-identical at tick 20. Its callers leak
through the same `VM_Call` path in principle; their frame garbage
happened to be deterministic. The fix covers all three modules.

## Fix

- `engine/code/qcommon/vm.c`: `VM_Call` reads only the export's
  arity (the existing `VM_Transcript_ExportArity` table, which
  covers game, cgame, and ui and falls back to 12 for unknown
  exports) into a zero-initialized argument array, in both the DLL
  and interpreter paths. The x86 compiled-VM path still passes the
  caller's stack directly; it is not built here and is left as
  upstream, noted for whoever revives it.
- `engine/code/qcommon/msg.c`: `MSG_WriteBits` zeroes the trailing
  byte when the bitstream ends byte-aligned. The length is
  unchanged, so packet sizes and the wire format are unchanged;
  only a previously undefined byte is now defined.
- `rust/netcode/src/message.rs`: the Rust `Writer` mirrors the C
  size convention, so it gets the same trailing-byte zero, plus a
  regression test with a dirty buffer
  (`a_byte_aligned_message_sends_a_zero_trailing_byte`).

Alternatives considered and rejected: masking the stack region or
the argument slots in `HashGuest` (hides the leak, loses coverage,
and leaves the packet byte); dropping the trailing byte from
`cursize` (changes packet lengths and every recorded
`packetBytes`, for a byte receivers ignore); passing twelve
explicit arguments at every `VM_Call` site (many sites, still
leaves the next caller to rediscover it).

## Verification

With the instrumentation still in and the fix applied, two
same-seed 2400-tick runs produced byte-identical guest dumps at
every dumped tick, byte-identical packet captures (4801 packets,
0 differing), and byte-identical ledgers.

Then, with the instrumentation reverted and a clean rebuild, the
checks that failed the determinism leg in the M2 audit, each with
`--negative-test` (so the determinism re-run and the fault legs
both run):

- `bot-match`: PASS (same seed identical, golden same, four faults
  noticed)
- `bot-match-maps`: PASS
- `ctf-match`: PASS
- `server-lifecycle`: PASS
- `network-schedule`: PASS (was already deterministic; regression
  check)

Plus `cargo test -p idt3-netcode` and `./tools/sanity.py --quick`.

## What remains unverified

- The exact host locals the leaked words aliased. The values are
  real-time-shaped and the mechanism (reading unpassed varargs) is
  proven by the frame layout and by the fix removing the diff, but
  no attempt was made to name the caller-frame slots.
- Other whole-memory hashes elsewhere (corpus sessions beyond the
  live-match checks) were not re-run; the live-match set above is
  the full list the audit named as failing.
- Whether recorded corpus goldens anywhere embed `gameMemory`
  values that will now change. The live-match goldens are semantic
  and matched. If a locked golden elsewhere holds raw hashes, it
  needs a re-record when this lands, because the argument slots
  are now zero instead of garbage.
- The x86 `VM_CallCompiled` path noted above.
