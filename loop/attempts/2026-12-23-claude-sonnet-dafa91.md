# Attempt 2026-12-23-claude-sonnet-dafa91

- Branch: `attempt/2026-12-23-claude-sonnet-dafa91`
- Baseline: `a10914b0d44b`
- Agent: claude-sonnet (exit 0)
- Harness: claude; provider: anthropic; model: sonnet; effort: default
- Session: `2838b321-aff4-4ce1-b7a1-8409f8e7359d`
- Agent time: 565s
- Tokens: in 72, cache read 2,963,500, cache write 109,753, out 34,626
- Cost, imputed API-equivalent, not billed (subscription plans): $1.0818 (reported by CLI)
- Outcome: merged
- Finished: 2026-12-23T08:33:04+00:00

Progress (ours vs legacy C): legacy elimination: not instrumented yet; 8.201% static LOC proxy (ours 36530 + shim 8925 vs legacy 508825 LOC; QVM guest excluded). See loop/README.md 'Progress metric'.

## Task: Download requests: whether a server lets a client download a pk3 (referenced list, id and Team Arena pak refusal, autodownload flags) and the words it refuses with (SV_WriteDownloadToClient) answered by rust/server

Behavior: 4 server simulation host (order 7) / client downloads: permission and refusal text

7.1 Server host is the system in progress; the top-cost legacy entries (huffman, COM_ParseExt scan, VM interpreter) are already Rust. Download permission is the next unowned piece of sv_client.c with a clean boundary: a name, the referenced-pak list and two cvars in, a verdict and fixed texts out; C keeps the file open/read and block window. Cost is ~0% (runs once per download request); validation risk is low because the C body is kept as reference and compared on generated requests.

Check for paths the seeded demo does not exercise: **none declared**

Predicted progress delta: 0.0% legacy eliminated. Actual measured: not instrumented this run

## Review questions

**What can a player, guest, or peer observe?** A client that asks a server to download a pk3 is refused (block 0, size -1, text) or served. Refused when the name is not a .pk3 on the server's referenced list, is an id pak (or Team Arena pak, with its own text), autodownload is off or UDP-limited (text depends on sv_pure), or the file cannot be opened; the server console gets the matching 'clientDownload' line. Nothing changes for allowed downloads.

**Which C structures were not carried over, and what replaced them?** The strrchr/pakbuf extension chop, the Cmd_TokenizeStringIgnoreQuotes re-tokenizing of the referenced list (which clobbered the shared command tokens), the unreferenced/idPack/missionPack flag trio with its nested ifdefs and the 1024-byte sprintf error-message ladder are gone from the product. Rust reads the stem, scans the list as a console line itself, returns a typed Denial and words it in one place; C keeps the file open, read and block window.

**Which quirks were kept, and which test covers each?** Kept: unreferenced beats id pak beats disabled beats missing (an_unreferenced_pak... and id_paks_are_refused_before_the_switch_is_looked_at unit tests; check compares all 6000 combinations); ext compared case-insensitively on the last dot only; names compare ignoring case and treating \ and : as /; the list is read with // ending it, /* */ skipped, 1024 names max, bytes over 0x7f as blanks (the_list_is_read_like_a_console_line, only_the_first_names_count; check generates comments and 1020+ names); id pak match is pak0..8 under the game dir and pak0..3 under missionpack (FS_idPak). The check's 8 faults and a do-nothing library are all caught.

**Which C files left the product build?** No whole file. The first-call block of SV_WriteDownloadToClient in sv_client.c is compiled only under IDT3_C_DOWNLOADS (reference).

## Evaluation (independent gate)

| Step | Status | Exit | Seconds |
|---|---|---|---|
| sanity | pass | 0 | 101.3 |
| gate-integrity | pass | 0 | 0.0 |
| build | pass | 0 | 25.5 |
| artifact-guardrails | pass | 0 | 0.5 |
| corpus | pass | 0 | 224.0 |
| checks | pass | 0 | 9.0 |
