# cbot-match: the client-side bot instrument drives a live match

Slice 1a of the cbot campaign (see `docs/cbot-campaign-plan.md`). Cbot
is a test instrument, not a player replacement: it connects like a
player, decides from client-visible snapshot state only, and emits
usercmds through `CL_CreateCmd`, where the engine stamps
`serverTime`. This slice is inert on purpose. It proves the plumbing
before steering and combat arrive in slice 1b.

The match is bot-match's shape: `aggressor`, free for all, four server
bots, and the same scripted keys for the local player. The keys stay
in the config in every leg, which is what makes the assertions mean
something:

- **cbot on** (`cl_cbot 1`): the console prints `CBOT active`, and
  the usercmds the server records for the local client are inert:
  zero movement, no buttons except respawn attack pulses, steady
  view angles, a real weapon. Scripted movement at the server would
  mean cbot intent failed to replace keyboard sampling. Packets and
  rendered scenes on (nearly) every tick prove snapshots and the
  prediction/render path stayed alive while cbot drove.
- **cbot off** (`cl_cbot 0`): no `CBOT` console line, and the
  scripted keys drive the local player exactly as in bot-match.
  The stronger no-perturbation evidence is bot-match's golden and
  the corpus, which never set `cl_cbot`; the cvars are read by name
  and never pre-registered, so guest cvar handles do not shift.
- **negative test** (`--negative-test`): the cbot-on leg repeats
  byte-identically (determinism), and `harness_cbot_fault inject`
  bypasses cbot intent inside the host. The inert assertions must
  then fail for the named reason, scripted movement reaching the
  server, not merely because the ledger differs.

Every leg sets the same cvars (`cl_cbot`, `cl_cbot_seed`,
`cl_cbot_debug`, `harness_cbot_fault`, plus the harness set), because
guests hold cvar numbers and one more cvar would shift them between
legs.

Slice 1b grows this check: varied angles and axes, distance traveled,
places visited, shots fired while an enemy is visible, weapon
switching, and the `still`/`blind` faults. Slice 2 adds correction
measurement; slice 3 adds AAS area coverage.
