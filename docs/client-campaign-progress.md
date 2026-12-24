# Client Campaign Progress (`client-host-campaign`)

Campaign owner: arbiter in the 7.2 client/network campaign chat.
Branch `client-host-campaign`, based on main `f489923`. Branch only;
Ryan merges. Plan: `docs/client-campaign-plan.md`.

Mission: Rust client host and clean transport contract, end to end.
Milestones: M5 boundary/transport/N-client harness/scaffold, M6 Rust
client beside the product, M7 flip/default/deletion with Ryan verdicts,
M8 closeout.

## Milestone log

### M5.1 Boundary and seam ledger (2026-12-24)

Ryan approved the 7.2 plan as written on 2026-12-24. Worktree
`~/workspace/idtech3-client-host` was created on branch
`client-host-campaign` from main `f489923`. Cbot remains parallel in
its own worktree and was not touched.

What landed in docs:

- `docs/client-campaign-plan.md`: binding rules, scope disposition,
  ownership/deletion boundary, transport contract, crossing ledger,
  unlinked-seam decisions, M5–M8 slices with acceptance, gate rules,
  and risks.
- `docs/architecture.md`: Client host and transport section stating
  the ownership shape executors build against.
- `docs/campaign-state.md`: current-campaign pointer updated to 7.2;
  server campaign history retained below it.

Boundary decisions recorded:

- Delete at M7.3: `cl_main.c`, `cl_parse.c`, `cl_input.c`,
  `cl_net_chan.c`, `cl_cgame.c`, `cl_scrn.c`, `cl_keys.c`, product
  paths in `net_chan.c`/`net_ip.c`, the `msg_t` product path in
  `msg_rust.c`, and the frame-order/packet-routing paths in
  `common.c` moved by M6.5. Source stays as reference.
- Retain with later owners: UI/console/cinematics 8.1, botlib 8.2,
  VoIP/Mumble 8.3, AVI 8.4, platform/filesystem/collision-shim/
  sound-glue/renderer-shim/harness observers Phase 9.
- Dedicated-mode behavior is covered through native UDP and remote
  clients. A polished native dedicated executable, system console,
  and master-server operations are deferred to Phase 9. The existing
  native server target does not link the binder library, and the
  Emscripten platform disables `BUILD_SERVER`, so there is no cheap
  link-only dedicated product hiding in the tree.
- All 179 crossings tagged 7.2 are classified in plan §3.1: 40
  delete/internalize, 9 retire, 8 retag 8.1, 1 retag 8.2, 3 retag
  8.3, 2 retag 8.4, and 116 retag Phase 9.
- All ten unlinked seams are decided retire-by-default in plan §3.2,
  including `idt3_rs_cmd_sanitize`. Relinking requires a named product
  caller in the M5.4 scaffold and an arbiter amendment before the flip.

Independent M5.1 audit: PASS WITH PUNCH LIST. The punch list required
the 40/9 delete/retire correction, M5.3 known-failure semantics for
the two punch items, exact retained owners for `sv_rust.c`, the UI
server-browser/address service, sound codec glue, and dedicated
null/platform files, named M5.2 adapter homes, supersession notes for
stale server-host pointers, and recorded docs-B0 evidence. Those doc
fixes are in this diff. No product code changed in M5.1.

Checks run (docs B0 exception, plan §2.4):

- `git diff --check`: pass.
- `python3 tools/check-rust-guardrails.py source`: pass, 310 seams
  and 97 retired.
- `./tools/sanity.py`: clean. Forbidden paths, asset guard, Rust
  guardrails, rewrite stats, cargo fmt/check/clippy/test, Python
  syntax, and check specs all pass.
- Seam/count script over `binder/seams.toml` and
  `binder/retired.toml`: 310 seams, 97 retired entries, 179 tagged
  7.2 (85 contract C-to-Rust, 18 contract Rust-to-C, 55 seam
  C-to-Rust, 21 seam Rust-to-C), ten unlinked seams with the §3.2
  expiries, classification sum 179.

Arbiter verdict: M5.1 accepted after the audit punch list was applied
and the checks above passed.

Next: M5.2 transport contract scaffold by the arbiter, then executor
fill for the in-memory, native UDP, and browser-callback adapters.

### M5.2 Transport contract scaffold (2026-12-24)

Arbiter scaffold landed for executor fill. No product wiring changed.

- `rust/netcode/src/transport.rs`: binding contract types and trait.
  Endpoint identity is opaque; endpoint facts carry display spelling,
  locality, and optional IP facts; capabilities name broadcast,
  multicast, discovery, master-server, authorize-server, and resolve;
  send outcomes are explicit; inbound datagrams carry sender facts.
  `InMemoryTransport` shape is scaffolded with three ignored
  acceptance tests.
- `rust/runtime` re-exports `netcode::transport`, so host crates depend
  only on `runtime` under the existing guardrails.
- `rust/host-native`: new crate with `UdpTransport` scaffold and two
  ignored acceptance tests. Socket addresses stay inside the adapter.
- `rust/host-web`: new crate with `CallbackTransport` scaffold and two
  ignored acceptance tests. The embedder owns signaling; the adapter
  owns exact-byte callback delivery and inbound queueing, and must not
  invent IP or LAN facts.
- Workspace members and `rust/Cargo.lock` updated for the host crates.

Checks run:

- `cargo test -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web`: pass. Seven new M5.2 acceptance tests are ignored
  for executor fill; existing touched-crate tests pass.
- `cargo clippy -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web --all-targets -- -D warnings`: pass.
- `python3 tools/check-rust-guardrails.py source`: pass, 14 crates,
  33 dependency edges, 310 seams, 97 retired.
- `git diff --check`: pass.

Next: M5.2 executor fill behind this scaffold. Public signatures,
field names, enum arms, and ignored acceptance tests are binding;
interface defects are escalated with evidence, not worked around.
