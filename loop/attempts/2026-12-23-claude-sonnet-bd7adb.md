# Attempt 2026-12-23-claude-sonnet-bd7adb

- Branch: `attempt/2026-12-23-claude-sonnet-bd7adb`
- Baseline: `869025855e28`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `d39a3695-d316-4e2b-88db-d3dc503704ac`
- Agent time: 477s
- Tokens: in 38, cache read 1,059,703, cache write 62,088, out 13,835
- Cost, imputed API-equivalent, not billed (subscription plans): $0.4927 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T03:02:47+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 6.998% static LOC proxy (ours 31136 + shim 7051 vs legacy 507497 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Snapshot pacing: when a client is due its next snapshot and how long its line needs to drain (SV_SendClientMessages turn order, SV_RateMsec) answered by rust/server

Behavior: 7.1 server host: snapshot rate (due time, download/backlog skip, loopback/LAN exemption, rate/maxRate/minRate metering)

Top-cost functions (huffman, COM_ParseExt, VM) already go through Rust and the rest is the GL backend or the wide cgame seam. Snapshot selection merged last; its other half in the same server host is rate pacing, a pure decision with a narrow seam (ints in, verdict out). Instruction cost is tiny; validation risk is low and the bot-match/server-lifecycle/network-schedule checks drive it every tick.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.01% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A peer sees the same snapshot cadence: a client is sent snapshots at its interval stretched by timescale, none while downloading, skipped (and marked rate-delayed) while fragments are queued, and metered by rate with UDP/IP header size; cvars sv_maxRate/sv_minRate are still corrected to 1000 in the console.

**Which C structures were not carried over, and what replaced them?** The interleaved if/continue ladder in SV_SendClientMessages and the in-place rate/rateMsec variable reuse plus Cvar_Set clamping in SV_RateMsec were not carried over. Replaced by server::Client::turn (an explicit Turn enum) and server::Line (effective_rate, wait); C keeps client_t, clocks, cvars and the LAN address test, and marshals plain ints.

**Which quirks were kept, and which test covers each?** Minimum rate wins over maximum; both limits floor at 1000 (Rust unit test limits_clamp_and_never_go_below_1000); the header is 28 bytes IPv4 or 48 IPv6 (ipv6_header_is_bigger); rate*timescale truncates to int (timescale_scales_rate_by_truncation); not-due beats download beats backlog, backlog marks delayed even for loopback (turn_order). Deliberate difference: a scaled rate truncating to 0 divided by zero (a Wasm trap) in C; Rust uses 1 byte/s.

**Which C files left the product build?** none as a file or symbol: SV_RateMsec and SV_SendClientMessages remain as C shells (the C bodies sit under IDT3_C_PACING), so sv_main.c and sv_snapshot.c still link.

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 28.8 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 20.6 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 203.4 |
| checks | pass | 0 | 0.1 |
