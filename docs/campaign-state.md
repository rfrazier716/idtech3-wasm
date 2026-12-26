# Campaign state

## Current campaign: 7.2 client host and network channel

Pointer for slice briefs: read this, then plan §2 and your slice in
`docs/client-campaign-plan.md`. Progress is in
`docs/client-campaign-progress.md`; design is in
`docs/architecture.md` (Client host and transport).

- Branch: `client-host-campaign`, based on main `f489923`. Ryan
  approved the plan as written on 2026-12-24. Worktree:
  `~/workspace/idtech3-client-host`. Cbot runs in parallel in its own
  worktree; do not touch it.
- Milestones: M5 boundary/transport/N-client harness/scaffold, M6 Rust
  client beside the product, M7 flip behind a flag then Ryan flip
  verdict, default-on then Ryan deletion verdict, deletion, M8
  closeout. Keep slices moving; escalate only plan changes,
  flip/default/deletion verdicts, and scope-changing defects.
- Current slice: campaign complete. Ryan merged PR #23 on
  2026-12-25 (merge 7aa2199); M8.3 hand-off record is in
  docs/client-campaign-progress.md.
  M8.3 hand-off merged main 4b10191 (botlib M2, PC parser,
  record v2) into the branch; seams 311 (2 cbot + 11 rust-pc
  feature-gated), retired 106. M7.3 deletion accepted after
  independent audit PASS WITH PUNCH LIST, no must-fix; the
  20-crossing Phase 9/8.1 deviation judged justified (deleting
  would have been renaming). Rust client is the only product
  client; ten C client/transport files out of the build, source
  retained as reference; retained adapters cl_retained.c /
  net_retained.c under 8.1/8.3/8.4/Phase 9. Cheap audit punch fixed
  at fba0e82 (md5 caller/owner, net_retained dispatch wording,
  dead CL_SetCGameTime/CL_AdjustTimeDelta deleted,
  CL_FirstSnapshot owner named, provenance wording, binder
  kind 28 cbot-gated, stale flag comments out). Punch carried:
  staged missing-pak + browser-cache roundtrip unrun, VoIP 8.3,
  bindings 8.1, endpoint cap 8192, refresh staleness, GUID
  transient, protocol 67/66 hang non-replication, S8
  virtual-clock, 20-crossing residue, cbot once-per-frame.
  M8.1 full verification and M8.2 docs truth-up done.
  Ryan flip verdict
  2026-12-25, exact words: "Approve the flip: make the Rust
  client default-on". M7.1 accepted behind IDT3_RUST_CLIENT
  at evidence tip 5f35f60 after independent M7.1g re-audit
  PASS WITH PUNCH LIST and no flip-blocking defect; M5 and
  M6 accepted. CMake option and tools/build.sh default ON
  (e182f88); explicit OFF buildable until the deletion
  verdict. Full B3 evidence on the default build at afe57a9
  (progress entry): corpus S1-S7 pass, S8 known
  virtual-clock only, named checks pass, CI run 51825615646
  all jobs success after disposing two pre-existing CI
  failures (corpus v3 test pin, UDP scenario test order).
  (Historical: deletion verdict given 2026-12-25, M7.3
  landed and accepted; see current slice above.)
- Scope that must not drift: clean datagram transport contract under
  unchanged engine/game code; client-redirect and packet-external pak
  punch items in M6.1; all ten unlinked seams retire by default;
  N-client/lockstep harness in M5.3; dedicated-mode behavior covered
  through UDP remote clients, polished native dedicated executable
  deferred to Phase 9; botlib 8.2, UI/console/cinematics 8.1,
  VoIP/Mumble 8.3, AVI 8.4, binder deletion/Emscripten removal Phase 9.
- Gate rule: harness/check fixes must prove they tighten or faithfully
  restore C behavior, with file/line and negative-test evidence. Never
  loosen standards, move a golden, drop a fault, or lower case volume
  without Ryan.
- Corpus: v3, S1-S7 pass, S8 only known virtual-clock failure.
  Threshold untouched. Wasm/JS size report-only, never gated
  (nuked on main 2026-12-24); size discipline returns Phase 9.
- Loop/systemd stays off. Say subsystem, never "organ".

## Previous campaign: server cutover

Full history is in `docs/server-campaign-progress.md`; the server plan
is `docs/server-campaign-plan.md`; design is in
`docs/architecture.md` (Server host).

- Branch: `main`. Server campaign merged 2026-12-24 as
  `9172199`; M4 closeout merged 2026-12-24 as `436a778`
  (Ryan authorized). Base: see `git log -1`.
- Milestone: M3 complete and merged. M4 closeout complete and merged:
  M4.1 full check run and M4.1b defect disposition done,
  M4.2 screenshots/status docs done (progress entry), M4.3 final audit
  PASS with punch list (progress entry); merged to main
  2026-12-24 as `436a778`, then 7.2 fresh chat. Corpus S7 bump done 2026-12-24 with Ryan approval:
  corpus_version 3, whole-corpus re-record, pack pinned
  be71a6f9 (progress entry with RCA/bisect).
  M2 complete and audited: pass with punch list G1–G5; G1/G2/G3/G5
  fixed in `75321e5`.
- Seams (`removed_by = "7.1 Server host"`): **0** (M3.13 deleted
  the 56; total 366 -> 310, c-to-rust 245 -> 189, retired
  88 -> 97). The flip (M3.11) added 42 crossings (9 host entries,
  15 engine services, 4 botlib adapter/lifecycle, 2 debug-polygon,
  6 botlib callbacks, 5 harness observers, atan2), each tagged
  7.2, 8.2, or 9. The 15 host/bot c-to-rust seams lost their
  `unlinked_until` at M3.13 (always linked); five seams whose last
  product caller left with the C server gained
  `unlinked_until = "2027-06-30"` (10 unlinked within expiry).
- Wasm size: 2,852,191 after deletion against the budget
  raised to 2,900,000 by Ryan decision 2026-12-24 (was
  2,750,000; pre-flip baseline 2,651,896, Rust host about 194k
  larger than the C server, deletion recovered only 2,322
  bytes dead-stripped). Size discipline returns at Phase 9.
- Open items: **G4** same-seed determinism is fixed and
  cherry-picked (`7f6198c`, M3.12 progress entry); the
  carve-out retired and determinism legs pass without it.
  P5 metering is operator tooling, open.
  The two M3.2 audit items are closed in the M3.4 scaffold: the
  reconnect line takes `ConnectFacts::from_text`
  (`NET_AdrToString(from)`), and the bot-seat scan complaint
  cannot occur (types differ, net_ip.c:402 returns before the
  print; proof in the M3.4 progress entry).
- 7.2 named scope (punch 3 remainder, Ryan 2026-12-24:
  fix what we can now, push into 7.2 what needs it; the
  other four fixed on branch punch3-fixes, progress entry
  same date). Two items are 7.2 plan scope, not progress
  carry: (1) client-redirect RunCommand output prints to
  the console instead of the seat; fixing it needs the
  remote client and transport 7.2 builds, catching
  scenario an rcon/redirect command from a remote client
  with the seat receiving the output. (2) packet-external
  pak counts 0/NULL in purity facts from the shim; fixing
  it needs a pure server with a client missing a
  referenced pak, catching scenario sv_pure 1 refusal
  wording and pak list against C. The 7.2 plan must name
  a slice for each. S8 virtual-clock: threshold untouched,
  test against a real build later (Ryan 2026-12-24).
- Wasm/JS size: reported only, never gated (Ryan, 2026-12-24,
  all campaigns). No merge or slice waits on size; discipline
  returns at Phase 9.
- Scaffold locations: M3.1b `rust/server/src/server.rs` (`Server`),
  `rust/runtime/src/server_host/` (`ServerHost`, `Engine`,
  `Step`/`EngineRequest`, `Game`/`call_game`), dry run in
  `rust/runtime/tests/server_host.rs`. M3.2 filled: seat lifecycle
  in `rust/server/src/server.rs` (`SeatSlot`,
  `ConnectStep`/`ConnectOutcome`/`DropStep`, `SeatEffect`), host
  orchestration in `server_host/mod.rs`
  (`connect_client`/`drop_client`/`enter_world`/`update_userinfo`,
  effects performed in C's order, console lines returned in
  `SeatOutcome`). Remaining `todo!()` bodies name M3.6/M3.7/
  M3.10 (and `send_queued`, M3.4/M3.11). M3.3 filled: `rust/server/src/world.rs` (guest entity
  view over the guest slice, `Server` world methods composing
  `sectors`/`link`/`clip`/`vantage`, 9 acceptance tests
  passing), `EntityData::footprint` in `server.rs`. Dry-run
  sector counts: C `sectorlist` expectation recorded
  2026-12-24 (aggressor, 37 filed, sectors 0-30) and committed
  in `rust/runtime/tests/server_host.rs`; the assertion stays
  ignored until M3.7 spawns through the real QVM. No host glue
  yet: the host assembles `Collision` and settles tallies from
  M3.7. M3.4 filled: `rust/server/src/wire.rs`
  (`SeatNetchan`, `Outgoing`, intake steps, gamestate) and
  host intake in `server_host/mod.rs`
  (`packet_event`/`execute_client_message`/
  `execute_client_command`/`send_client_gamestate`/
  `transmit_message`/`transmit_next_fragment`/`ask_authority`).
  Every transmit
  goes through the M3.4 wrapper (`prepare_transmit`/
  `next_transmit`): the outgoing-sequence mirror is exact
  only under that rule, and M3.6 snapshots must not bypass
  it (M3.5 downloads transmit through it). Every OOB send goes through
  `send_oob` framing. The M3.4 scaffold defect is closed
  by amendment `ca32b83`: `ask_authority` takes `from: Peer`
  and the fallback `challengeResponse` send lives inside it.
  M3.5 filled: `rust/server/src/ucmds.rs` (purity settling,
  download begin/next/stop/done, the open/write round, the
  `voip` command) and host `execute_ucmd` plus
  `send_download_message(s)` in `server_host/mod.rs`;
  `SeatEffect::SnapshotNow` is performed where it arises
  since M3.6 commit 1 (host `send_client_snapshot`). `voip` is live in this build
  (`USE_VOIP` defaults on), so the voice packet path landed
  as an `[M3.4][amend]` commit: speex skipped, opus relayed
  to recipient seat queues (`SeatVoice::queue`), and
  `Server::write_voice` composes queued packets into a
  snapshot message for M3.6 to call. `pure-clients` (6 -> 8
  faults) and `download-requests` (8 -> 10) are re-rooted
  crates-native in `[gate]` commits, case volume unchanged
  (6000, 1500 under faults), expires 2027-01-22.
- Open design finding: `send_queued`'s engine ask (packet-delay
  queue ownership) is M3.4/M3.11. The `fs_write` opener finding
  closed in the M3.7 scaffold (`fs_open_write` service).
- Historical next step, completed: **milestone audit**, then merge (M3.13
  deletion complete 2026-12-24: flag gone, nine C server
  files retired, 13 binder modules and 56 seams deleted;
  M3.12 corpus S1-S6 pass, S7 only portal-far, S8 only
  virtual-clock, G4 carve-out retired; harness audit and
  size-budget escalation in the M3.13 progress entry).
  M3.10 complete: spawn/shutdown/restart sequences
  filled, every EngineRequest exercised, real-QVM
  dry run spawn -> match -> map_restart -> map change
  -> shutdown passing (10288 traps), adapter default
  raise verified unreachable (classify set == adapter
  134 cases), transcript fixture assigned to M3.12
  corpus ledger (recorder scenario not reproducible
  in dry run), 627 tests, seams 56. Amendments:
  JoinMulticast request, PakChecksums names,
  resume_matches accepts Failed, sv_running alias
  settled. M3.9b complete: fill plus
  five `[gate]` re-roots (kicks 8->10, kicknum 6->8,
  bannum 6->8, map-orders 8->10, map-restart 8->10;
  volumes preserved; stand-ins and every fault caught;
  expires 2027-01-22). M3.9b fill landed:
  `operator_orders` second entry filled over
  `kicks`/`orders` decisions, host `perform_orders`
  (drops with zombie stamp, spawn/restart as requests,
  warmup configstring through the bulletin),
  `ban_authorize` over binder-resolved
  `AuthorizeAddress` facts (arbiter ruling: no new
  crossing). Ban list/file/listing stay M2.4a's
  (`Lobby::bans`). M3.9a complete: operator bodies + host
  dispatch (607 tests), status-table/seat-lookup/
  console-chat re-rooted crates-native in `[gate]` commits
  (faults 8->10, 9->11, 8->10; volumes preserved;
  stand-ins caught; expires 2027-01-22). M3.8
  done: bot dry run host-linked in `harness/bot-dry-run/`
  (real botlib + adapter, angelyss on aggressor, 1200
  frames, 1200 usercmds, 1016 units traveled, no fault;
  README there carries the run command and the
  sv_mapChecksum discrepancy M3.10 must explain: AAS
  recorded -412133527 vs computed 675546089, product
  loads the pair). `ServerHost::game_command` landed
  (M3.7 todo). Transcript fixture blocked on M3.10 spawn
  inputs (blocker sharpened in the ignored test), or
  M3.12 corpus ledger. M3.7 commit 2 filled:
  `sv_bot_rust.c` adapter (not in the product build,
  compile-checked standalone), observer tick, real-QVM
  and sector-count dry runs passing against dist/baseoa
  (spawn sector seed-dependent, recorded), transcript
  blocked on M3.10 spawn-matched inputs. Commit 1 filled:
  `qvm::Module`, `QvmGame` activation stack, 39 core traps
  in `traps.rs` dispatch (remainder/unknown take the C
  default arm until M3.8), nested queue (drop-in-trap,
  overflow, bot think, captured bot commands), observer
  after dispatch with spoil verdict, `Engine::bot_frame`
  deleted for `GameCall::BotAiStartFrame`. Offsetof probe
  verified `EntityFields::SHARED` and caught ping byte
  (452, was word 16) and the finish_drop disconnect post
  order; both fixed. Amendments and divergences are in
  the progress entry. M3.6 filled: domain frame/schedule in
  `rust/server/src/frame.rs` (`calc_pings` with guest ping
  write, `check_timeouts`, `begin_frame`/`tick_clocks`/
  `finish_frame`, `frame_msec`, `heartbeat_due`,
  `post_configstring`), host `frame`/`send_queued` in
  `server_host/mod.rs`, 600-frame dry run passing (one bot
  + one human, dedicated bot point, snapshots through the
  wrapper, send_queued fragment/queue drain at rate wait).
  Remaining ignored tests after M3.7 commit 1:
  `snapshot_entity_set_matches_c_ledger_sample` (ledger
  hashes only, unblocks M3.12 flip),
  `first_thousand_traps_match_c_recording` (M3.8/M3.10). Open findings carried:
  `FS_FileIsInPAK` has no engine service (`purity_game`
  arrives in facts); `Engine::fs_read` cannot report a
  negative count; frame cvar corrections ride back as one
  `RunCommand` request, killserver/wrap holds name the
  action with no tick (shutdown-plus-map is M3.10's, map
  name not in facts); heartbeat console line cannot name
  the master (resolution/naming caller's); begin-frame
  configstring readers cannot see guest
  `SVF_NOSERVERINFO` until M3.7; `send_queued`'s plain
  return cannot carry download console lines, a transmit
  raise step, or rate cvar corrections. Runtime gained a
  `collision` dev-dependency for the dry run's synthetic
  map (arbiter-approved shape).
- Ryan direction (2026-12-24, progress entry same date) —
  TABLED (Ryan, Dec 24 08:02 CST): snappiness instrumentation
  with per-session old/new assignment
  (seed-deterministic in harness, drawn at connect deployed,
  synthetic users first, one percentile summary payload per
  match) and a replay input farming tool (demo carries only the
  recording client's usercmds; other players reconstructed and
  labeled; N-client injector composes tapes into one seeded
  match). Tooling slices T1-T4 are parked; they start only if
  Ryan revives them. (M3.12/M3.13 landed and M3 audited since;
  this bullet is history, not a gate.)
- After M3.2: M3.3 world, M3.4 intake, M3.5 client
  commands, M3.6 snapshots/frame, M3.7 game VM and traps [F],
  M3.8 bot dry run + transcript, M3.9a/b operator commands, M3.10 spawn [F],
  M3.11 flip behind flag [F], M3.12 flag on [F], M3.13 deletion.
- Rules that bite: no longjmp over Rust; defect-flag over contortion;
  gate edits only as plan §2.2 allows, in `[gate]` commits, fault
  counts never drop (G1 lesson); max 2 attempts per slice, then
  escalate; never touch `main`; loop stays disabled.
