# Assembled client check (M6.6)

Deterministic assembled dry run for the Rust client host beside the
product: one local client and four remote clients (all full
`runtime::ClientHost` instances with fake retained services/input and
fake or real cgame guests) against the Rust `ServerHost`, plus two bot
seats, over both the in-memory transport and native UDP loopback
through a driver-owned impairment proxy. Virtual clock, named
impairment (delay, duplicate, reorder, dropped redundant usercmd),
reconnect, pure refusal, packet-external pak refusal, and demo
record/playback run in one scenario family per transport.

    python3 harness/checks/assembled-client/check.py --negative-test
    python3 harness/checks/assembled-client/check.py --negative-test \
        --assets dist/baseoa

With `--assets`, check.py extracts `vm/qagame.qvm`, `vm/cgame.qvm`,
`maps/aggressor.bsp`, and pack demos from the pk3s in that directory
into the scratch output and the drive loads the real QVMs and replays
the real demos, printing per-demo state hashes as a regression ledger.
Without assets the same legs run with fake guests and a synthetic
recorded demo; the ledger names `assets=0` so the two shapes are never
confused. Assets are never committed.

## Shape

- `drive.rs`: crates-native over `runtime`, `client`, `server`,
  `netcode`, and `host-native`. It never links the binder.
- `check.py`: builds the drive as a generated Cargo package, runs the
  clean family twice and compares the ledger (determinism), verifies
  required legs and case-volume floors, and with `--negative-test`
  runs the do-nothing stub plus every named fault.
- No corpus session and no golden. Expectations are outcome legs;
  demo hashes are printed ledger values, not compared goldens.

## Required legs

Local plus four remote clients active on distinct seats, bots,
impairment recovery, reconnect, pure refusal, packet-external pak
refusal, demo playback, in-memory transport, UDP transport, QVM
guests, usercmd sequencing under impairment, and deterministic rerun.

## Faults

`--negative-test` must catch spoiled local locality, dropped
sequencing recovery, snapshot impairment, disabled bots, broken
reconnect, honest pure report from the wrong client, spoiled
packet-external facts, truncated demo, dropped UDP leg, and spoiled
QVM guest, plus a do-nothing stand-in. Faults spoil an input, a
schedule entry, or a fact; they never edit a printed verdict. Fault
count and case volume never drop.

## Limitations, exact

Retained-service bodies stay with their owners (8.1/8.3/8.4/Phase 9);
the fake services record calls and answer cgame service traps with 0,
so real-cgame evidence is guest execution and trap order, not flipped
product rendering/HUD. The server game is the permissive fake except
for the optional real-qagame init/run-frame leg; bot seats are
allocated seats with bot-frame calls, not botlib thinking (8.2). The
packet-external leg models intake facts crates-natively and does not
execute the C shim; product evidence remains
`tools/tests/test_packet_external_shim.py` plus build/artifact
guardrails; the leg models the C `BASEGAME`/`BASETA` facts, while the
product binder currently substitutes `baseoa` for the game directory
(`binder/src/server_host.rs`), a divergence named for the arbiter
rather than silently modeled. UDP remotes are loopback sockets whose endpoint locality
is presented as Remote to the client domain so the challenge path
runs; the proxy is what makes impairment deterministic over UDP.
Environments that refuse UDP `sendto` (this VM, EPERM) fail the UDP
leg loudly; they never skip it into a pass.
