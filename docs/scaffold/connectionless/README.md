# Scaffold: `connectionless` check (M2.2)

Placeholder for `harness/checks/connectionless/`. It lives here, outside
the gate, because `tools/sanity.py` requires a complete `check.json` in
every `harness/checks/*` directory and the loop would select an
unfinished check. M2.2 moves these files there in its `[gate]` commit and
adds `check.json`, `driver.c` (the reference arms with stubs, the
`packet-routing` driver pattern), `stub.c` and the stream generator.

- `drive.rs`: the Rust arm over `server::Lobby`. Its signatures are the
  scaffold, and it compiles against `rust/server` (proved at scaffold time
  with a throwaway package like `material-parse/check.py` generates).
- `check.py`: the steps, each `NotImplementedError`.

To write in M2.2: the stream format (one event per line: settings,
datagram, unreached, forget, clear, rand), and the re-rooting pattern for
M2.4/M3.5/M3.9 in the check's README.
