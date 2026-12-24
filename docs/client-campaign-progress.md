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

### M5.2 Transport adapters filled (2026-12-24)

Executor fill behind the `9100b73` scaffold. No product wiring, C,
harness, or seam changes. Crossing delta: none, 310 seams / 97 retired
unchanged.

- `InMemoryTransport`: send/recv/resolve/take_sent/inject filled.
  Resolve is by display spelling; capability destinations queue for
  the driver like endpoint sends. Refusal ordering is now contract
  text in `transport.rs`: `TooLarge` first, then
  `UnknownEndpoint`/`Unsupported`, then the adapter outcome, identical
  across all three adapters and tested in each.
- `CallbackTransport`: inject/resolve/send/recv filled. Local
  refusals return before the embedder callback runs; capability
  destinations and callback outcomes (including `WouldBlock`) pass
  through; no IP/LAN facts are invented.
- `UdpTransport`: resolve/send/recv filled. Resolve accepts socket
  addresses, bare IPs, `host:port`, and bare hostnames through std;
  missing port defaults to 27960 and `localhost` is loopback, as
  `NET_StringToAdr` behaved; DNS answers prefer the bound socket's
  family. Endpoint identity is stable per socket address across
  resolve and receive. Display is legacy `addr:port` / `[addr]:port`;
  locality is Local for loopback, Lan for RFC1918/link-local/ULA
  (legacy `Sys_IsLANAddress` ranges, no interface membership), else
  Remote. Receive is nonblocking (`WouldBlock` is `Ok(None)`) and
  delivers oversize peer datagrams whole; `max_datagram` is a send
  fact, never a truncation point.
- All seven ignored scaffold acceptance tests now pass, plus eleven
  added tests: refusal ordering in each adapter, capability-true
  queueing/passthrough, resolve-unsupported in each adapter, UDP
  endpoint stability, resolve defaults/locality/display, empty
  receive, oversize inbound whole, max-size datagram whole, and
  callback-not-invoked on local refusal. One scaffold test bug fixed:
  the in-memory reorder test mislabeled the oldest-first outbox takes,
  so it asserted in-order delivery under a reorder name; it now takes
  first/second correctly and asserts reordered, duplicated delivery.

Divergences and surprises:

- UDP broadcast/multicast/master/authorize destinations report
  `Unsupported` even when capability flags claim them: the scaffold
  `Destination` carries no group, master, or authorize address, so
  there is no honest target to send to. Flags alone do not create an
  address. A later scaffold that wants UDP broadcast/discovery must
  add service endpoint facts to the contract; until then UDP callers
  should leave those flags false. In-memory queues and callback
  passes through, because the driver/embedder owns reachability there.
- This sandbox refuses UDP `sendto` with EPERM (bind works, TCP
  loopback works, connected-UDP `send` works; `sendto`/`sendmsg` do
  not). The four UDP loopback test legs probe first and skip loudly
  with an `eprintln!` there; every assertion runs where sending is
  permitted. The adapter never fakes a refused send, and the
  connect-per-send workaround was rejected because a connected socket
  filters inbound peers. Loopback legs therefore did not execute in
  this environment and need one run where UDP sending is permitted
  before M5.2 acceptance is claimed in full.

Checks run:

- `cargo fmt --manifest-path rust/Cargo.toml --all --check`: pass.
- `cargo test -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web`: pass. netcode 25, host-native 7, host-web 6,
  runtime 45+26, one pre-existing ignored M3.12 transcript test.
  UDP loopback legs skipped under EPERM as above.
- `cargo clippy -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web --all-targets -- -D warnings`: pass.
- `python3 tools/check-rust-guardrails.py source`: pass, 310 seams,
  97 retired.
- `python3 tools/check-review-triggers.py --range 9100b73
  --c-ref engine/code/qcommon/net_chan.c
  --c-ref engine/code/qcommon/net_ip.c`: nothing flagged.
- `./tools/sanity.py --quick`: clean. Full `./tools/sanity.py`:
  clean, including workspace cargo check/clippy/test.
- `git diff --check`: pass.

Next: M5.3 remote and N-client harness, after arbiter audit of M5.2
and one UDP-loopback run in an environment that permits `sendto`.
