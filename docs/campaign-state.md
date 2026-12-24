# Campaign state (server cutover)

Pointer for slice briefs: read this, then plan §2 and your slice in
`docs/server-campaign-plan.md`. Full history is in
`docs/server-campaign-progress.md`; design is in
`docs/architecture.md` (Server host).

- Branch: `server-cutover-campaign`. Base for next slice: see
  `git log -1` (M3.1a docs commit on `75321e5`).
- Milestone: M3, server flip and seam deletion (14 slices).
  M2 complete and audited: pass with punch list G1–G5; G1/G2/G3/G5
  fixed in `75321e5`.
- Seams (`removed_by = "7.1 Server host"`): **56** now, 56 through
  M3.12, **0** at M3.13. The flip (M3.11) adds 34 new crossings
  (10 host entries, 10 engine services, 5 botlib adapter/lifecycle,
  6 botlib callbacks, 3 harness observers), each tagged 7.2, 8.2,
  or 9; exact names in plan M3.1 and architecture.md.
- Open items: **G4** same-seed determinism failure (pre-existing,
  M2 audit): needs a decision before M3.12 acceptance can pass as
  written, and before M4. P5 metering is operator tooling, open.
- Wasm size budget: not a concern for this campaign (2026-12-23
  direction); do not shrink code to fit it.
- Scaffold locations: none yet. M3.1b creates
  `rust/server/src/server.rs`, `rust/runtime/src/server_host/`, and
  the fake-engine/fake-game dry-run harness.
- Next slice: **M3.1b** [F] scaffold code: `Server`, `ServerHost`,
  `Engine`, `Step`/`EngineRequest`, `call_game`, dry-run harness,
  `todo!()` bodies naming their owning slices (M3.2–M3.10).
- After M3.1b: M3.2 seats, M3.3 world, M3.4 intake, M3.5 client
  commands, M3.6 snapshots/frame, M3.7 game VM and traps [F],
  M3.8 remaining traps, M3.9a/b operator commands, M3.10 spawn [F],
  M3.11 flip behind flag [F], M3.12 flag on [F], M3.13 deletion.
- Rules that bite: no longjmp over Rust; defect-flag over contortion;
  gate edits only as plan §2.2 allows, in `[gate]` commits, fault
  counts never drop (G1 lesson); max 2 attempts per slice, then
  escalate; never touch `main`; loop stays disabled.
