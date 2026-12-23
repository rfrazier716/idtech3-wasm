# Attempt 2026-12-23-rescue-2026-12-23-claude-opus-2fe9e1-gat

- Branch: `attempt/2026-12-23-rescue-2026-12-23-claude-opus-2fe9e1-gat`
- Baseline: `cbe46a200863`
- Agent: claude-opus (exit None)
- Harness: claude; provider: anthropic; model: opus; effort: default
- Agent time: -
- Tokens: tokens unknown
- Cost, imputed API-equivalent, not billed (subscription plans): cost unknown
- Outcome: merged
- Finished: 2026-12-23T04:42:40+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 7.408% static LOC proxy (ours 32904 + shim 7727 vs legacy 507808 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Snapshot message: delta basis choice and entity list adds/updates/removals answered by rust/server (rescue of 2026-12-23-claude-opus-2fe9e1)

Behavior: 7.1 server host / snapshot sending: the svc_snapshot body a client receives (delta reference choice, flags, area bits, player state and entity list deltas against the reference frame or the baselines)

Rescue: the prior attempt's work was complete and only failed artifact-guardrails because MSG_WriteDeltaPlayerstate (seam idt3_rs_msg_write_player) lost its last product caller once SV_WriteSnapshotToClient moved to Rust, so the linker GCs it; marked unlinked_until like the other seams orphaned by 7.1 slices. The top legacy costs (huffman, COM_ParseExt, the interpreter) are already substituted; CL_CgameSystemCalls and the R_* hot paths wait for the client host and the renderer cutover. In 7.1 the snapshot message is the next server behaviour with a clean boundary (one frame pair in, message bytes out), written with the already-Rust netcode codec. Executed-instruction cost is small (one call per snapshot per client, merge over tens of entities); validation risk is low because the bytes are observed by the corpus packet/decoded-snapshot scenarios under loss/delay/reorder and lifecycle.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A connected client (or demo recorder) receives the svc_snapshot body: server time, delta age byte, snap flags (rate-delayed, not-active, server bit), area bits, player state delta and entity adds/updates/removals. Bytes must be identical to the C reference; peers see no change.

**Which C structures were not carried over, and what replaced them?** SV_EmitPacketEntities's index-pair walk with oldnum/newnum = 99999 sentinels and the clientSnapshot_t *oldframe/NULL-with-lastframe=0 encoding were not carried over: rust/server uses a Basis enum (Nothing, TooOld, Overwritten, Frame(age)) chosen by Client::basis, a Ring view (states slice + stored count) with Span lists iterated via rem_euclid, and a peekable merge of two iterators where an exhausted list sorts last. The baseline is a closure lookup, not direct sv.svEntities access; bad numbers return Err(BadNumber) instead of Com_Error inside the codec.

**Which quirks were kept, and which test covers each?** Age byte is the sequence difference truncated to 8 bits even for an acknowledgement from the future (basis_follows_the_acknowledgement: Frame(-2)); too-old threshold is PACKET_BACKUP-3 i.e. age 29 (same test); ring 'still holds' uses strict first > stored - len (same test); not-active client always gets a full resend with NOT_ACTIVE flag (header_and_flags); areabytes clamped to 32; sv_padPackets svc_nop padding (header_and_flags); the C debug prints for out-of-date packet/entities are kept via return codes.

**Which C files left the product build?** None as a whole file: SV_EmitPacketEntities and the C body of SV_WriteSnapshotToClient are compiled out of sv_snapshot.c (#ifdef IDT3_C_REPORT, reference only), and MSG_WriteDeltaPlayerstate (msg_rust.c) is no longer linked (seam idt3_rs_msg_write_player marked unlinked_until 2027-06-30).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 41.1 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 14.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 204.4 |
| checks | pass | 0 | 0.3 |
