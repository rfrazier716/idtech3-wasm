# Attempt 2026-12-23-claude-sonnet-6f3d06

- Branch: `attempt/2026-12-23-claude-sonnet-6f3d06`
- Baseline: `eec8e415843f`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `16bdeca8-59ed-4a89-9a23-e3adafc6ba61`
- Agent time: 539s
- Tokens: in 52, cache read 1,825,660, cache write 90,441, out 30,381
- Cost, imputed API-equivalent, not billed (subscription plans): $0.8482 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T02:50:32+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.945% static LOC proxy (ours 30876 + shim 6993 vs legacy 507416 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Packet channel: numbering, fragmenting and judging arrivals (Netchan_Transmit/TransmitNextFragment/Process, net_chan.c) answered by rust/netcode channel

Behavior: 7.2 network channel: sequence numbers, qport, challenge checksum, fragmenting of long messages, stale/duplicate/spoofed discard, dropped-packet counting

Top-cost legacy functions (huffman, COM_ParseExt, VM_CallInterpreted) already go through Rust; the rest is GL backend or the wide cgame seam. The netchan is the next unsubstituted behavior in the 7.2 order, with a narrow seam (sequencing numbers + bytes in, datagram or verdict out) and an existing deterministic loopback-impairment check (network-schedule: loss, delay, reorder, duplicates, server fragments) that observes it. Instruction cost is small (a few thousand packets per demo).

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.05% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** Packets on the wire are byte-identical: sequence with top bit for fragments, client qport, challenge checksum unless legacy, fragment start/length, and the empty trailing fragment when a message is an exact multiple of 1300. Peers see the same discard of out-of-order/duplicate/spoofed packets; showpackets/showdrop console output is unchanged.

**Which C structures were not carried over, and what replaced them?** The function bodies of Netchan_Transmit, Netchan_TransmitNextFragment and Netchan_Process (hand-written msg_t header writes/reads, in-place fragment reassembly into msg->data) were not carried over. Replaced by rust/netcode channel.rs: Sending and Receiving values that produce a Datagram or an Arrival verdict enum, with the header as one builder; C keeps netchan_t, the socket, the clock and logging, and marshals four sequencing numbers each way.

**Which quirks were kept, and which test covers each?** Packet 1 has checksum 0 for any challenge (covered by the Rust spoofed-packet test); a fragment exactly FRAGMENT_SIZE long is followed by an empty one (Rust fragment test, lengths 1300/1301/3900/5000); only the continuing fragment is kept and a missed one waits for resend, with dropped already counted (lost-fragment test); too-short headers read as -1 as before; a too-large assembled message is dropped without resetting the fragment length (network-schedule check, server fragments=2).

**Which C files left the product build?** none as a file or symbol: the Netchan_* entry points remain as thin C shells over the seams, so net_chan.c still links; the sequencing logic left them.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 40.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 19.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 200.1 |
| checks | pass | 0 | 8.0 |
