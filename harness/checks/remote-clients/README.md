# Remote clients check (provisional, M5.3)

Dedicated-mode server behavior with at least four remote scripted clients,
plus listen-server/local-client coverage, under a virtual clock and seeded
impairment. This is the 7.2 proof harness built before client code moves:
scripted protocol clients speak stock datagrams to the Rust server host over
the in-memory transport contract, and the ledger records console lines,
packets, seat state, and client-observed outcomes in deterministic order.

    .venv/bin/python harness/checks/remote-clients/check.py --negative-test

## Shape

- `drive.rs`: crates-native Rust arm over `runtime`, `server`, and
  `netcode`. It owns a fake engine/game, scripted clients, impairment
  schedule, and ledger printing. It never links the binder.
- `check.py`: builds `drive.rs` as a generated Cargo package, runs the
  scenario family, verifies required outcome legs, and with
  `--negative-test` runs the do-nothing stub plus every named fault.
- No corpus session and no golden. Expectations are C-correct behavior
  stated as outcome legs, not current-product snapshots.

## Required legs

Connect, gamestate, snapshots, usercmds, rates, packet duplication,
fragments during impairment, reliable-command overflow, timeout,
reconnect, pure refusal, download refusal, rcon, client-redirect output,
packet-external pak/download judgment, dedicated-mode no-local-client
operation, and listen-server/local-client operation.

The packet-external pak/download leg encodes C-correct behavior from
the start and M6.1 turned it green without changing the expectation.
The client-redirect leg is disposition-driven re-rooting, not a
literally unchanged expectation: M6.1 proved no producer of a
client-seat redirect existed in C or Rust, deleted the dead arm, and
re-rooted the leg to the surviving C seat print mechanism
(`SV_SendServerCommand` print to one seat). Both are required legs,
zero known failures.

## Faults

`--negative-test` must catch deliberate breakage of sequencing, fragment
handling, reliable commands, rate handling, timeout, reconnect, pure
refusal, download refusal, rcon, client-redirect signature, and
packet-external pak signature, plus a do-nothing stand-in. Fault count
and case volume never drop. A fault that only changes a known-failure
signature still counts as caught only when check.py distinguishes it from
the named known failure.

## Implementation (M5.3 fill)

Four scenario families, ten scripted clients, virtual clock only, seed
`0x5eed1337c0de0001`:

- Dedicated: heartbeat to a master endpoint with no local seat, four
  remote clients (challenge, squeezed connect, gamestate, enter),
  usercmds under delay/reorder/duplication, twenty 50 ms snapshot frames
  (`rate`/`snaps` cadence 20/5/9/20), duplicated reliable command run
  once, download refusal, packet-external paks, rcon wrong/correct,
  client-redirect model, reliable overflow (65 game-posted server
  commands), timeout, and reconnect from the same endpoint.
- Listen: one loopback client (no challenge, `ip\localhost`, unthrottled
  rate) plus two remotes, all active with snapshots.
- Fragments: a 2600-byte configstring makes the gamestate fragment;
  fragment 1300 is dropped, fragment 2600 arrives early
  (`MissedFragment`, nothing delivered), a duplicate is `Stale`, and the
  gamestate resend assembles exactly once with a duplicated middle
  fragment.
- Pure: honest `cp` accepted; wrong-checksum client dropped on first
  move with the `Unpure Client...` disconnect and broadcast.

Clean-run case volume after M6.1: 512 datagrams scheduled and
delivered, 1 dropped, 2 duplicated, 2 reordered, 2 delayed, 87
frames, 17 legs, 11 faults, 0 known failures. Floors in check.py are
unchanged (474 datagrams / 73 frames minimum). Impairment is named per datagram in the schedule;
faults spoil an input, act, or schedule entry (dropped redundant move
packet, dropped final fragment, skipped reliable sequence, spoiled
rate, keepalive during timeout, wrong reconnect challenge, honest `cp`
from the wrong client, servable download request, spoiled rcon
password, packet-redirect target, C-correct pak facts), never a printed
verdict.

Snapshot parsing is protocol-level: header, areamask, player delta
against the retained frame, and the entity terminator. The synthetic
world links no guest entities, so entity-delta parsing is not claimed.

M6.1 disposition of the two former known failures:

- Client-redirect: no producer of `Redirect::Client(seat)` existed
  in C or Rust (producers were None and Packet/rcon; C seat output
  rides `SV_SendServerCommand` print). The dead arm was deleted from
  runtime/binder/shim, and this leg now posts a real print server
  command to Alpha's seat and observes delivery to Alpha only. The
  signature fault spoils the target seat to Bravo.
- Packet-external paks: intake facts are C-correct
  (`BASEGAME`/`NUM_ID_PAKS` 9, `BASETA`/`NUM_TA_PAKS` 4 unless
  standalone), so `baseq3/pak0.pk3` and `missionpack/pak2.pk3` are
  refused with C wording. The signature fault spoils facts back to
  counts-zero/NULL/current-dir and both files are served, so it is
  caught. The fake `PakChecksums` is binder-accurate: `referenced`
  holds checksum numbers, `referenced_names` holds names, and host
  download policy reads `referenced_names` (M6.1 fix).
  Limitation: this drive models intake facts crates-natively; it
  does not execute the C shim in `sv_rust.c`. Product-level evidence
  is `tools/tests/test_packet_external_shim.py`, which observes the
  shim assignments and binder mapping the product build compiles,
  with negative mutations, plus the product build/artifact
  guardrails recorded in progress.
