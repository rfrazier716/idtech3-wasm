# Attempt 2026-12-23-claude-sonnet-e63cc5

- Branch: `attempt/2026-12-23-claude-sonnet-e63cc5`
- Baseline: `76c34420bd65`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `2d15771a-b69f-4453-ab83-6f378d190799`
- Agent time: 291s
- Tokens: in 42, cache read 1,262,617, cache write 65,759, out 11,835
- Cost, imputed API-equivalent, not billed (subscription plans): $0.5077 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T12:58:31+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.603% static LOC proxy (ours 38194 + shim 9763 vs legacy 509508 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Ban by seat: banUser and banClient refuse the host's seat through rust/server

Behavior: Operator ban commands (SV_Ban_f, SV_BanNum_f): whether the named seat is the host (refused) or goes on to the authorize-server ban

Top-cost legacy functions (huffman increment, COM_ParseExt, VM_CallInterpreted) are already answered by Rust; what remains of the server operator commands is the two ban-by-seat bodies, which duplicated the host test that server::kick(Kick::Seat) already owns. Small, clean boundary (existing idt3_rs_sv_kick seam, no new seam); low validation risk. The authorize-server network step stays in C as it is the host/network boundary.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.005% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** banUser/banClient on the host's loopback seat print 'Cannot kick host player' and send nothing; any other occupied seat sends the 'banUser a.b.c.d' packet and prints 'was banned from coming back'; nobody is dropped.

**Which C structures were not carried over, and what replaced them?** The duplicated NA_LOOPBACK test in both ban bodies is replaced by one query of server::kick(Kick::Seat) through the existing kick seam (SV_KickSeats with the no-drop flag); no new structure.

**Which quirks were kept, and which test covers each?** The message says 'Cannot kick host player' for bans too; the seat lookup's refusals (bad slot, not active) stay as is. bannum check covers each.

**Which C files left the product build?** None: the C test stays under IDT3_C_KICKS as reference; the loopback comparison leaves the product path, no file leaves the build.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 104.0 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 16.9 |
| artifact-guardrails | pass | 0 | 0.6 |
| corpus | pass | 0 | 223.9 |
| checks | pass | 0 | 5.8 |
