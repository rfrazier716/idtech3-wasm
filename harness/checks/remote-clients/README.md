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

The client-redirect and packet-external pak/download legs encode
C-correct behavior from the start. Until M6.1 they are named known
failures with exact signatures; M6.1 turns them green without changing
the expectation. Encoding current wrong behavior and flipping the
expectation later is a gate defect.

## Faults

`--negative-test` must catch deliberate breakage of sequencing, fragment
handling, reliable commands, rate handling, timeout, reconnect, pure
refusal, download refusal, rcon, client-redirect signature, and
packet-external pak signature, plus a do-nothing stand-in. Fault count
and case volume never drop. A fault that only changes a known-failure
signature still counts as caught only when check.py distinguishes it from
the named known failure.
