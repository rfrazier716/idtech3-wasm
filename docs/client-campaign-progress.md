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

### M5.2 amendment: honest UDP service capabilities (2026-12-24)

Arbiter audit of `5a710c7` found one contract defect before M5.2
acceptance: UDP broadcast/multicast/master/authorize reported
`Unsupported` even when capability flags claimed them, because
`Destination` carried no broadcast port and the adapter had no
configured service endpoints. Capability facts must be honest; flags
alone do not create an address, and success must not be faked.
Crossing delta: none, 310 seams / 97 retired unchanged.

- Contract: `Destination::Broadcast` is now
  `Destination::Broadcast { port: u16 }`. The port is the
  engine-chosen protocol fact; the broadcast address remains
  adapter-owned. In-memory and callback adapters/tests updated.
- `UdpTransport` gains `set_multicast_endpoint`, `set_master_server`,
  and `set_authorize_server`, each resolving/interning the endpoint
  and storing it as that service destination. Configuration alone
  does not grant a capability the supplied flags withheld.
- `UdpTransport::capabilities()` returns effective capabilities:
  broadcast only for a supplied flag on an IPv4 socket, discovery
  only with effective broadcast, and multicast/master/authorize only
  when supplied and configured. Bind enables `SO_BROADCAST` for a
  supplied broadcast flag on IPv4.
- UDP send: `TooLarge` first; broadcast goes to
  `255.255.255.255:port`; configured service destinations send to
  their configured endpoint; unconfigured or withheld services report
  `Unsupported` for that capability.
- Tests added/updated: honest capabilities before and after service
  configuration, configuration not granting withheld capability,
  IPv6 socket not claiming broadcast/discovery, unconfigured services
  unsupported despite supplied flags, configured
  multicast/master/authorize sending to the configured loopback
  endpoint, and broadcast `Sent` where UDP sending is permitted.

Checks run locally:

- `cargo fmt --manifest-path rust/Cargo.toml --all --check`: pass.
- `cargo test -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web`: pass. netcode 25, host-native 10, host-web 6,
  runtime 45+26, one pre-existing ignored M3.12 transcript test.
  UDP loopback legs skipped locally under the EPERM probe; this VM
  refuses UDP `sendto`, so those legs did not execute here.
- `cargo clippy -p idt3-netcode -p idt3-runtime -p idt3-host-native
  -p idt3-host-web --all-targets -- -D warnings`: pass.
- `python3 tools/check-rust-guardrails.py source`: pass, 310 seams,
  97 retired.
- Full `./tools/sanity.py`: clean.
- `git diff --check`: pass.

Next: run `idt3-host-native` tests on the GCP host where UDP
`sendto` is permitted, record that result, then arbiter audit of
M5.2 before M5.3.

UDP loopback execution after push: on GCP host
`instance-20261221-044228`, in a fresh `~/idtech3-client-host-check`
clone at `ce9b267`, `~/.cargo/bin/cargo test --manifest-path
rust/Cargo.toml -p idt3-host-native -- --nocapture` passed 10/10 with
no EPERM skip output. The loopback, configured-service, broadcast,
endpoint-stability, oversize-inbound, and max-datagram legs therefore
executed where UDP `sendto` is permitted. The existing host checkout
and loop processes were not touched.

Arbiter verdict: M5.2 accepted. The amendment fixed the honest-capability
defect, local checks passed, and the UDP loopback legs executed on the
GCP host with no EPERM skip. Next is M5.3 remote and N-client harness.

### M5.3 Remote and N-client harness scaffold (2026-12-24)

Arbiter scaffold landed in `harness/checks/remote-clients/` as a
`[gate]` commit. `check.py` owns the required legs, exact known-failure
signatures for client-redirect and packet-external paks, the fault list,
do-nothing stub handling, and `--negative-test`. `drive.rs` is the
crates-native Rust arm scaffold over `runtime`, `server`, and
`netcode`; its scenario body is executor fill. `check.json` roots the
check at `idt3-runtime`, `idt3-server`, and `idt3-netcode`, expires
2027-06-30, and keeps the check scoped rather than per-slice.

Checks run: `git diff --check` pass, guardrails source pass with
`remote-clients` in the checks-have-teeth list, `./tools/sanity.py
--quick` clean. The check itself does not pass yet because `drive.rs`
scenario fill is the executor slice.

Next: M5.3 executor fill. Gate rule applies: C-correct expectations,
named known failures until M6.1, faults and stub caught, no golden, no
case-volume or fault-count drop.

### M5.3 Remote and N-client harness fill (2026-12-24)

Executor fill landed in `harness/checks/remote-clients/drive.rs`
(crates-native over `runtime`/`server`/`netcode`, fake engine with real
per-seat netcode channels, permissive recording fake game, scripted
protocol clients over the in-memory transport contract), plus README
implementation notes and exact `docs/coverage.md` rows. No product code,
no binder crossings, no corpus/golden changes; `check.py`/`check.json`
unchanged, so no four-point gate record is owed. Crossing delta: none;
310 seams, 97 retired.

Scenario family: dedicated (heartbeat, four remotes, usercmd impairment,
snapshot/rate cadence, packet duplication, download refusal,
packet-external paks, rcon, client-redirect model, reliable overflow,
timeout, reconnect), listen (loopback plus two remotes), fragments
(2600-byte configstring gamestate under drop/reorder/duplicate, resend
recovery), pure (honest accepted, wrong dropped with C wording).
Virtual clock only, seed `0x5eed1337c0de0001`. Clean-run case volume:
10 clients, 4 scenarios, 474 datagrams scheduled/delivered, 1 dropped,
2 duplicated, 2 reordered, 2 delayed, 73 frames, 15 legs, 11 faults,
2 known failures. Snapshot cadence over twenty 50 ms frames:
20/5/9/20 (snaps 20, snaps 5, rate 1000, rate 25000). Snapshot parsing
is protocol-level (header, areamask, player delta, entity terminator);
the synthetic world links no guest entities.

Known failures, exact signatures, C-correct expectations unchanged:
`known-failure client-redirect output-to-console-not-seat` and
`known-failure packet-external-paks counts-zero-null`. Both model the
current shim explicitly (no crates-native `Redirect::Client` producer
found; packet-external intake facts `game_paks = 0`, mission NULL/0,
current game dir), documented in the check README. Their signature
faults spoil the redirect target to packet and supply C-correct pak
facts respectively, and both are caught.

Divergence/defect named for M6.1: host download policy reads referenced
pak names from `PakChecksums.referenced`, but the binder fills that
field from `FS_ReferencedPakChecksums()` and puts names in
`referenced_names`. The drive fake follows the field the host reads so
the pak-count known failure is isolated; product code untouched.

Checks run (`.venv` absent, `python3` used and recorded):

- `python3 harness/checks/remote-clients/check.py --negative-test`:
  pass, 15 legs pass, 2 known failures named; stub and all 11 faults
  caught (sequencing, fragments, reliable, rate, timeout, reconnect,
  pure, download, rcon, client-redirect-signature,
  packet-external-paks-signature).
- `cargo fmt --manifest-path rust/Cargo.toml --all --check`: pass.
- `python3 tools/check-rust-guardrails.py source`: pass, 310 seams,
  97 retired, `remote-clients` in checks-have-teeth.
- `./tools/sanity.py`: clean.
- `git diff --check`: pass.

Next: arbiter audit of M5.3, then M5.4 client-host scaffold.

### M5.3 arbiter acceptance (2026-12-24)

Independent audit verdict: PASS WITH PUNCH LIST. Arbiter reran
`python3 harness/checks/remote-clients/check.py --negative-test`:
15 legs pass, 2 known failures named, stub caught, all 11 faults
caught. Executor fill is `dc2b576`.

Punch-list disposition:

- Client-redirect is model-only evidence until M6.1. No Rust producer
  of `Redirect::Client(seat)` exists; producers are `Redirect::None`
  and `Redirect::Packet`, with `Redirect::Client` only in binder
  marshaling. The drive model faithfully mirrors `sv_rust.c`
  packet-capture versus client fallthrough to console, and the
  signature fault distinguishes seat/console/packet modeled outcomes,
  but no product producer or shim route runs in that leg. M6.1 must
  replace the model with the real producer/shim route or delete the
  dead scaffolding with evidence under the gate rule. It must not turn
  green by editing the model. Rcon request addressing is real host
  evidence; rcon output delivery is modeled the same way and named
  here.
- `PakChecksums` field mismatch is explicit M6.1 acceptance scope.
  Host download policy passes `checksums.referenced` where
  `server::download::judge` expects pak names; binder/C fill
  `referenced` with checksum numbers and `referenced_names` with
  names. M6.1 fixes the policy input to `referenced_names`, updates
  dry-run fakes that put names in `referenced`, and updates this
  check's fake to binder-accurate fields. Until then M5.3 download
  evidence proves refusal wording and count judgment under modeled
  facts, not product referenced-download serving.
- Case-volume floors are now enforced in `check.py` on the clean run:
  clients 10, scenarios 4, datagrams 474, delivered 474, dropped 1,
  duplicated 2, reordered 2, delayed 2, frames 73. Gate record: C
  behavior is the M5.3 scenario family itself; old shape printed
  volume without asserting it; new shape parses the ledger and fails
  below floors; positive evidence is the clean negative-test run
  above, negative evidence is a synthetic ledger with clients=9
  failing `case volume clients=9 below floor 10`. This tightens the
  check and changes no expectation.
- Browser transport reference pattern, recorded for M5.4/M6: the
  existing Generals web layer guts networking to a peer object with
  `send`/`onMsg`/`destroy`, one negotiated DataChannel per peer opened
  `ordered: false, maxRetransmits: 0`, drop-on-not-open UDP semantics,
  virtual endpoint identity assigned outside the engine, pluggable
  signaling, loopback peer behind the same interface, and bounded
  drop-oldest inbound queues. 7.2 follows that shape without portal
  coupling: signaling stays outside the engine, the browser adapter
  presents opaque endpoints and datagrams, and no virtual-IP or
  socket vocabulary enters engine/game code.

Arbiter verdict: M5.3 accepted after punch-list records and volume
floors. Next is M5.4 client-host scaffold.

### M5.4 Client-host scaffold (2026-12-24)

Arbiter scaffold landed: `rust/client` domain crate (`no_std`,
`forbid(unsafe_code)`, netcode-only dependency until abi/formats are
actually used), `runtime::ClientHost` composition root with cgame
guest, retained-service, input-service, and raising-request shapes,
expected flip crossings with later owners, fake transport/cgame/
services in `rust/runtime/tests/client_host.rs`, and ignored
acceptance tests naming M6.1 through M6.6. No product wiring and no C
changes. Crossing delta none: 310 seams, 97 retired.

Retained-service owners are in the scaffold signatures: UI/console/
cinematic 8.1, voice 8.3, AVI 8.4, renderer/audio/platform Phase 9.
Server-browser state is owned by `rust/client`; retained UI reads it
through `ClientHost::browser_entries`, with endpoint identity and
spelling from transport facts. Cbot injection enters through
`ClientCore::inject_usercmd`, never through a second transport.

Interface defects named before fill: none blocking. `abi`/`formats`
are sanctioned client dependencies but intentionally not declared
until a body uses them, so clippy stays warning-free.

Checks run: cargo test for `idt3-client` and `idt3-runtime` pass,
clippy on both crates with `-D warnings` pass, guardrails source pass
(15 crates, 35 edges, client in no_std and unsafe-forbidden lists),
sanity --quick clean, binder cargo check for wasm32-unknown-unknown
pass. Native binder check fails on pre-existing wasm32 layout
assertions and is not the binder check shape. Next: M5 audit, then
M6.1 executor fill.

### M5 audit and scaffold amendment (2026-12-24)

Fresh M5 audit verdict: PASS WITH PUNCH LIST. Boundary, seam
arithmetic, transport shape, remote-clients gate, and scaffold
placement verified clean. Must-fix items landed before M6.1:

- Effect shape is now fillable: `client::Effect`/`Effects` carry
  ordered datagrams, console lines, redirect output, and errors;
  `runtime::HostStep` carries effects plus raising requests;
  `Request::RunCommand` names redirect target and capture;
  `Resume` returns done/failure/captured output; `PakFacts` separates
  referenced names from checksums and carries base/mission identity
  and counts for M6.1 pure/download judgment.
- Browser peer lifecycle: `CallbackTransport::remove_endpoint`
  destroys endpoint facts and queued datagrams, inbox is bounded at
  256 drop-oldest with a dropped counter, and a not-open DataChannel
  reports explicit `WouldBlock` rather than silent queueing.
- UDP multicast honesty: `set_multicast_endpoint` now requires an
  actual multicast group address and joins it; unicast spellings are
  refused and tested.
- Retained-service crossings are exact per service with owners, frame
  arguments are named, and `ClientHost` composes the input service
  with a fake in tests.
- Architecture embedding API aligned to pluggable signaling with no
  portal coupling; campaign state points at M6.1.

Full B0 for the amendment is recorded in the commit report: full
cargo test, touched-crate clippy, guardrails source, full sanity,
remote-clients negative test, and `git diff --check`.

Arbiter verdict: M5 accepted after amendment. Next is M6.1 executor
fill: connection/session, pure/download facts including the
PakChecksums fix, and client-redirect disposition.

### M6.1 Connection and session (2026-12-24)

Executor fill behind the amended M5 scaffold. `rust/client` now owns
connection/session domain behavior: connect (local skips challenge,
remote challenge with client-challenge echo), resend at
RETRANSMIT_TIMEOUT 3000, disconnect/reconnect, timeout after >5
frames, connectionless challengeResponse/connectResponse/infoResponse/
statusResponse/echo/print/keyAuthorize/motd/getserversResponse,
server browser entries with ping, status requests, MOTD request and
packet, authorization request (IPv4 non-LAN only, standalone off),
rcon wording and send, pure checksum command, and PakFacts judgment
with names/checksums separate. `runtime::ClientHost` performs ordered
effects through the transport contract (in-memory/UDP/browser peer
alike), drains intake, and resumes captured redirect output as an
effect. Small signature additions recorded: ClientSettings plain
values (protocol/legacy/gamename/qport/client_challenge/server_name/
standalone/anonymous/cdkey/authorize+motd+rcon endpoints and text),
ClientCore session fields, connect_to/reconnect/rcon/ping/status/
connectionless methods, ClientHost disconnect/reconnect/rcon/ping/
status/poll_transport. No new crossings; 310 seams, 97 retired.

Product fixes:

- PakChecksums mismatch fixed: host download policy passes
  `checksums.referenced_names` (names) to `server::download::judge`,
  not `referenced` (checksum numbers). Dry-run fake and
  remote-clients fake are binder-accurate.
- Packet-external pak facts fixed in `sv_rust.c` SV_PacketEvent:
  `BASEGAME`/`NUM_ID_PAKS` (9) and `BASETA`/`NUM_TA_PAKS` (4), mission
  NULL/0 only under STANDALONE, matching sv_client.c
  SV_WriteDownloadToClient (lines 1314-1319). No current-dir
  substitution.
- Client-redirect disposition: dead scaffolding deleted. Producer
  evidence: no Rust producer of `Redirect::Client` existed
  (producers were None and Packet/rcon at server_host mod.rs), binder
  only marshaled it, shim only fell through to console; C has no
  client-seat redirect either (rcon packet redirect in sv_main.c
  SVC_RemoteCommand, seat output via SV_SendServerCommand print).
  Deleted the arm from runtime Redirect, binder redirect codes
  (packet keeps code 2), sv_rust.h enum, and shim fallthrough
  comment. Seat delivery is proven by the remote-clients leg posting
  a real print server command to Alpha's seat.

Gate transition (`[M6.1][gate]`, four-point record): C behavior is
seat print delivery (sv_main.c SV_SendServerCommand) and id/Team
Arena download refusal (sv_client.c:1138-1142, 1314-1319). Old shape:
15 required legs plus two exact known-failure signatures modeled in
the drive. New shape: 17 required legs, zero known failures,
volume floors unchanged; packet-external expectation unchanged, while
the client-redirect leg is disposition-driven re-rooting to the
surviving C seat print mechanism, not a literally unchanged
expectation; signature faults now
spoil the seat target (Alpha->Bravo) and pak facts (C-correct ->
counts-zero/NULL/current-dir). Positive evidence: clean run 17 legs
pass, 512 datagrams/87 frames (above 474/73 floors). Negative
evidence: stub and all 11 faults caught, including both signature
faults. This tightens the check; no fault or case volume dropped.

Checks run (`.venv` absent in this worktree, `python3` used):

- `cargo fmt --manifest-path rust/Cargo.toml --all --check`: pass.
- Full `cargo test --manifest-path rust/Cargo.toml`: 663 passed,
  0 failed, 7 ignored (M6.2-M6.6 acceptance plus pre-existing).
- Clippy `idt3-client` + `idt3-runtime` `--all-targets -D warnings`:
  pass.
- Guardrails source: pass, 310 seams, 97 retired.
- `remote-clients --negative-test`: 17 legs pass, 0 known failures,
  stub and 11/11 faults caught.
- `connectionless --negative-test`: pass, 12/12 faults caught.
- `pure-clients --negative-test`: pass, 8/8 faults caught.
- `download-requests --negative-test`: pass, 10/10 faults caught.
- Review triggers vs cl_main.c: 7 naming findings, reviewed as
  behavior-contract naming, no 1:1 port structure.
- Full `./tools/sanity.py`: clean. `git diff --check`: pass.
- Product build: pass (`tools/build.sh`, emsdk from
  ~/workspace/emsdk). Wasm 2,853,051 bytes, report-only per Ryan
  2026-12-24 (ceiling nuked, Phase 9 keeps size discipline).
- Artifact guardrails: pass after building reference map
  (189 exported, 121 imported, retired C gone, 445 host imports).
- Binder wasm32 check: pass.
- Menu/map smoke and network-schedule negative test: not run to
  completion in this worktree; no harness pack present and
  network-schedule reference match did not finish without it.
  Recorded as environment blocker, not a pass.

Audit fix pass (2026-12-24, independent audit FAIL): server browser
completed (local broadcast/multicast scan on four ports, global/master
request generation including IPv6/extended and legacy gamename forms,
favorites refresh, visible-ping queue with overflow replacement,
getserversResponse/getserversExtResponse IPv4/IPv6 parse with dedupe,
global/overflow caps and parsed/total counts, infoResponse gamename
and protocol rejection with matching-ping and local-scan-only entry
rules, statusResponse matching-request only with C settings/players
print format). Packet-real disconnect queues reliable `disconnect`
and emits three sequenced packet writes; reconnect disconnects/clears
and requires a host-drawn fresh client challenge. Client PakFacts
judgment is real (pure report computation, name/checksum count,
base/mission identity, exact report match) and the host disconnects
on bad judgment, queues `cp` once per server id on clean facts.
Connectionless fixes: challengeResponse records state and connect is
emitted by next-frame check_for_resend; cdkey is first 32 bytes then
alphanumeric filter; authorize/MOTD resolution goes through the
transport adapter with C resolving/resolved/failure lines and no send
on failure; print is MSG_ReadString-truncated and sanitized; stale
client RedirectTarget::Client deleted. Signature additions recorded:
Destination::Multicast { port }, reconnect(now_ms,
fresh_client_challenge), expanded PakFacts/PakJudgment,
StatusRequest facts/time_ms, PingRequest ring behavior, browser list
split (local/global/overflow/favorites, num_global_servers -1
awaiting), ClientSettings authorize/MOTD/master/net/max-ping fields,
ClientHost browser and service-resolution methods, runtime Step
re-export. No new crossings; 310 seams, 97 retired.

Packet-external limitation, exact: the remote-clients drive models
intake facts crates-natively and does not execute the C shim.
Product-level evidence is tools/tests/test_packet_external_shim.py
(shim assignments plus binder mapping, negative mutations caught)
with the product build and artifact guardrails below.

Checks run for the fix pass:

- Full cargo test: 668 passed, 0 failed, 7 ignored. Client tests
  cover browser parse/dedupe/overflow, scan/request generation,
  info/status rules, packet disconnect sequences 1/2/3, reconnect
  fresh challenge, cdkey/authorize/MOTD/print, pure judgment.
- Clippy touched crates (client/runtime/netcode/host-native/host-web)
  --all-targets -D warnings: pass. Guardrails source: pass.
- Named checks: remote-clients 17 legs, stub and 11/11 faults;
  connectionless 12/12; pure-clients 8/8; download-requests 10/10.
- Shim test: 3 tests pass, negative mutations caught.
- Full sanity: clean. Review triggers vs cl_main.c/cl_net_chan.c:
  7 findings, reviewed as behavior naming, no 1:1 structure.
- UDP client-host scenario: in-memory host test passes locally; UDP
  test skips loudly on this VM (sendto EPERM) and executed on GCP
  instance-20261221-044228 at 948f14c: getchallenge, challengeResponse,
  squeezed connect, connectResponse, three disconnect packets
  sequences 1/2/3, pass.
- B3 on GCP instance-20261221-044228, checkout
  ~/idtech3-client-host-check at 948f14c, legitimate pinned pack
  (sha256 be71a6f9...c2f30, copied from the m4-closeout tree on that
  host) and v3 gate cache from that host's main tree: product build
  pass, wasm 2,853,273 bytes report-only; artifact guardrails pass
  after reference map; menu smoke pass; map smoke (aggressor) pass;
  network-schedule --negative-test pass, six faults caught.
- Corpus on GCP: S1 demo, S2 ffa, S3 ffa-shouse, S4 ctf, S5
  lifecycle, S6 netsched, S7 scenes pass; S8 synthvm fails only the
  known virtual-clock subcheck (normal play max delta 18ms < 130ms).
  No corpus or golden changes.

Next: M6.2 snapshots, gamestate, downloads, demo.

Arbiter verdict (2026-12-24): M6.1 accepted. Independent re-audit
PASS WITH PUNCH LIST at 4de4bb3; B3 at 948f14c covers accepted code
(delta progress-only). Non-blocking punch: packet-external product
evidence is source-observation plus build/artifact guardrails, not
C shim execution; future product download scenario closes it.
M6.2 starts.

### M6.2 Snapshots, gamestate, downloads, and demo (2026-12-24)

Executor fill behind the M5 scaffold (`rust/client/src/parse.rs`,
host sequenced intake in `runtime::ClientHost::packet`). Domain now
owns: server-message opcode loop with reliable-ack clamp, server
command storage/dedupe and `get_server_command` intercepts
(disconnect/bcs0-2/cs/map_restart/clientLevelShot), gamestate parse
(configstrings, baselines, clientNum, checksumFeed, serverinfo/
systeminfo legs, pure state), snapshot delta parse (areamask,
playerstate, entity merge-walk vs old frame/baselines, removal,
invalid-delta discard with C wording, ring validity, ping),
download state machine (init/next/complete, block/EOF/refusal/
wrong-block/create-failure/checksum legs, donedl restart), demo
record (gamestate synthesis, demowaiting, seq/len framing, stop
tail), demo playback (record parse, truncated/oversize wording,
protocol check), and timedemo counters/summary/log. Host intake is
channel-real: runt/wrong-endpoint/state gates, fragment assembly,
stale drop, legacy decode. File/filesystem/cgame-load boundaries
are ordered effects (`FileCreate/Append/Rename/Close`,
`RestartFilesystem`, `LoadLevel`); cgame delivery timing and
first-snapshot remain M6.4, frame lifecycle M6.5, voice playback
8.3 (wire skip only). Signature additions recorded: `Snapshot`,
`Timedemo`, effect file/load variants, PakFacts download/demo host
facts, ClientSettings download/demo plain values, client->abi
dependency (sanctioned in guardrails), host feed/record methods.
No new crossings; 310 seams, 97 retired. Size report-only.

Known limitations, exact: systeminfo cvar-store warnings need the
8.1 cvar store (domain records serverId/pure/cheat/fs_game legs);
HTTP download redirection is off in the Emscripten product
(`USE_HTTP OFF`) and not modeled; demo auto-name existence scan is
a host fact; packet-external product evidence remains the M6.1
source-observation punch.

Checks run (local VM unless named):

- `cargo fmt --all --check`: pass.
- Full cargo test: 675 passed, 0 failed, 6 ignored (M6.3-M6.6 plus
  pre-existing). New client tests cover gamestate/snapshot delta/
  removal/invalid-delta, malformed wording, bcs/cs/disconnect,
  download flow and malformed cases, demo roundtrip/truncated/
  oversize/timedemo, pure cp; host test covers channel-sequenced
  gamestate+snapshot and duplicate drop.
- Clippy client+runtime `--all-targets -D warnings`: pass.
- Guardrails source: pass, 15 crates, 36 edges, 310/97.
- remote-clients negative: 17 legs, stub and 11/11 faults.
  download-requests 10/10, pure-clients 8/8, connectionless 12/12.
- snapshot-codec locally: codec cases pass but demos not read (no
  pack in this worktree), recorded as environment limit, not pass;
  GCP run below covers it.
- Review triggers vs cl_parse.c: 18 findings, reviewed as
  behavior naming / output-parameter shape, no 1:1 structure.
- Sanity quick: clean. `git diff --check`: pass.
- B3 on GCP instance-20261221-044228, checkout
  ~/idtech3-client-host-check at 05ea70d: product build pass, wasm
  2,853,009 bytes / JS 228,353 report-only; artifact guardrails
  pass after reference map; menu smoke pass; map smoke
  (aggressor) pass; network-schedule --negative-test pass, six
  faults caught; snapshot-codec --negative-test pass (50,260
  cases, 10 demos, 11,748 snapshots, 0 differences).
- Corpus on GCP at 05ea70d: S1 demo, S2 ffa, S3 ffa-shouse, S4
  ctf, S5 lifecycle, S6 netsched, S7 scenes pass; S8 synthvm
  fails only the known virtual-clock subcheck (normal play max
  delta 18ms < 130ms). No corpus or golden changes. Full sanity
  clean locally.

Next: M6.3 input and usercmd path. Ready for arbiter audit.

Audit fix pass (2026-12-24, independent audit FAIL, three must-fix):

1. `fs_game` systeminfo leg: pair scan now skips the leading empty
   field (Info_NextPair shape, cl_parse.c:392-430), so `fs_game`
   actually matches; invalid check is `FS_InvalidGameDir` exactly
   (files.c:3138: ".", "..", '/', '\\' — `baseoa.v2` is valid).
   Tests assert set (incl. dotted), invalid warning + cleared for
   `..` and `a/b`, and absent-clears.
2. Pure checksums: `downloads_complete` queues `cp`
   unconditionally, matching `CL_DownloadsComplete` ->
   `CL_SendPureChecksums` (cl_main.c:2161, 1914); the pure-server
   gate is gone. Judgment refusal remains the host-fact check in
   `send_pure_checksums`. Test: non-pure gamestate queues `cp 77`.
3. Real demos through the Rust client: durable runner
   `rust/client/examples/demo_replay.rs` feeds pack demos record by
   record through `ClientCore::feed_demo` and prints observable
   state. Run on GCP instance-20261221-044228,
   ~/idtech3-client-host-check at 1f1e921, demos extracted from
   dist/baseoa pk3s: all 10 demos, 11,758 messages, 11,748
   snapshots, 197 server commands, 0 invalid deltas, zero errors,
   final snapshot valid in every demo (e.g. demo088-test1:
   client_num 0, mapname oa_shouse, 27 nonempty configstrings,
   final snap time 307200, 31 entities, final command seq 214).
   Snapshot total matches the snapshot-codec C-driver total over
   the same 10 demos at the same commit (50,260 cases, 11,748
   snapshots, 159,714 entity updates, 0 illegible, 0 differences,
   negative test pass). Coverage demo row cites this evidence.
   Punch: demo protocol retry/open selection is the host's
   CL_WalkDemoExt walk, recorded at `start_demo_playback`.

Checks for the fix pass: fmt pass; full cargo test 677 passed,
0 failed, 6 ignored; clippy client+runtime --all-targets
-D warnings pass; guardrails source pass (310 seams, 97 retired);
remote-clients negative 17 legs, stub and 11/11 faults; full
sanity clean; git diff --check pass. B3 rerun on GCP at 1f1e921:
product build pass, wasm 2,853,009 bytes / JS 228,353 report-only;
artifact guardrails pass; menu smoke pass; map smoke (aggressor)
pass; network-schedule --negative-test pass; snapshot-codec
--negative-test pass (above); corpus `tools/corpus.py run --all`
S1-S7 pass, S8 synthvm fails only the known virtual-clock
subcheck (max delta 18ms < 130ms). No corpus or golden changes,
no new crossings.

Next: M6.3 input and usercmd path. Ready for re-audit.

Arbiter verdict (2026-12-24): M6.2 accepted. Re-audit PASS WITH
PUNCH LIST at d7b5cd9. Non-blocking punch: demo-replay state hashes
printed without C-derived ledger yet; record as regression ledger
in a later slice. M6.3 starts.

### M6.3 Input and usercmd path (2026-12-24)

Executor fill (`rust/client/src/input.rs`, usercmd-bearing
`write_packet`, host input/send methods). Domain now owns:
kbutton state with two-key holding and partial-frame msec
(cl_input.c IN_KeyDown/Up, CL_KeyState), bindings needed by input
(set/get/key-for/unbindall, CL_ParseBinding `+` command key/time
discrimination, catcher rules, non-button commands as ordered
console effects for the 8.1 boundary), key down/up state and
anykeydown, mouse intake with filter/accel (both styles, pure-Rust
no_std sqrt/pow), joystick axis intake/move, view angles
(adjust/mouse/joystick, pitch wrap clamp, centerview), command
creation (buttons incl. talk/any/walking, key/mouse/joystick move,
weapon/server-time/angle finish), cmd ring, packet writing
(reliable piggyback, clc_move/clc_moveNoDelta, packetdup count
clamped 0-5, MAX_PACKET_USERCMDS wording, checksum-feed key),
maxpackets pacing (clamp 15-125, download 50ms, connect 1000ms,
loopback/LAN force), and prediction timing inputs
(first-snapshot, adjust-time-delta reset/fast/slow/extrapolated,
timeNudge clamp, never-backwards). Cbot injection preserved
exactly: `ClientCore::inject_usercmd` enters the same ring/packet
path, removable with its host wrapper, no second transport.
Signature additions recorded: `InputAction`, `KeyButton`,
`OutPacket`, `PredictionTiming`, expanded `InputState`,
ClientSettings input plain values (cl_main.c defaults), core
cmds/cmd_number/out_packet_info/last_packet_sent/prediction,
host key/action/mouse/joystick/binding/send_cmd/prediction
methods. No new crossings; 310 seams, 97 retired. Size
report-only (Ryan 2026-12-24 ceiling nuked on main; this branch
artifact output still prints the old budget wording, numbers only
used).

Limitations, exact: escape/console/UI/cgame key delivery and
console editing remain 8.1/M6.4 (catcher state recorded, bound
commands returned as effects); VoIP record button state only,
voice 8.3; cgame prediction movement M6.4 (timing inputs here);
rate is userinfo/server snapshot pacing, client packet pacing is
maxpackets as in C.

Checks run:

- fmt pass; full cargo test 684 passed, 0 failed, 5 ignored
  (M6.4-M6.6 plus pre-existing). New tests: scripted input packet
  decoded byte-level (header longs, reliable, clc_move, count,
  delta usercmd) and deterministic identical bytes on rerun,
  partial-frame/two-key, packetdup/maxpackets/reliable overflow,
  joystick/mouse-filter/inject, prediction loss/latency samples,
  binding/catcher/talk/any; host M6.3 acceptance test un-ignored.
- Clippy client+runtime --all-targets -D warnings: pass.
  Guardrails source: pass, 310/97. remote-clients negative:
  17 legs, stub and 11/11 faults.
- Review triggers vs cl_input.c: 188 findings repo-wide,
  reviewed as behavior naming/output-parameter shape.
- Full sanity: clean. `git diff --check`: pass.
- B3 on GCP instance-20261221-044228, checkout
  ~/idtech3-client-host-check at 4f5e8c1: product build pass,
  wasm 2,853,009 / JS 228,353 report-only; artifact guardrails
  pass after reference map; menu smoke pass; map smoke
  (aggressor) pass; network-schedule --negative-test pass, six
  faults caught, prediction misses settle after drain.
- Corpus on GCP at 4f5e8c1: S1-S7 pass; S8 synthvm fails only
  known virtual-clock subcheck (max delta 18ms < 130ms). No
  corpus/golden changes.

Next: M6.4 cgame host and screen orchestration. Ready for audit.

Arbiter verdict (2026-12-24): M6.3 accepted. Audit PASS WITH PUNCH
LIST at 7555bea. Punch: C-derived usercmd packet fixture at flip;
cinematic send gate recorded in M6.5 lifecycle. M6.4 starts.

## M6.4 cgame host and screen orchestration (executor, ready for audit)

Commit 55e6f42. Built beside product: cgame VM lifecycle
(init args in C order, primed, shutdown clearing catcher/commands
before guest shutdown), trap dispatch for the domain-owned cgame
traps (print/error, argc/argv/args, add/remove command, send
client command, updatescreen nested draw, glconfig/gamestate
guest images, snapshot number/get-snapshot guest image,
server-command delivery with map_restart/clientLevelShot
intercepts, current/get/set usercmd, key state/catcher/binding,
snapvector, guest memset/memcpy/strncpy, math, testprint; bad
trap wording incl. CG_CM_LOADMODEL and camera traps C leaves
unhandled), snapshot/usercmd access for prediction (parse-entity
ring 8192, get_parse_entity/current_snapshot_number bounds and
wording), configstring modification through gamestate image and
server-command delivery, first-snapshot (NOT_ACTIVE does not
activate, active-action effect), cgame time adjustment
(primed first snapshot, demo first-frame skip, invalid-snap
wording, local pause, timeNudge/never-backwards via M6.3
prediction timing), rendering/screen-field orchestration as
ordered ScreenCall values matching SCR_DrawScreenField /
SCR_UpdateScreen (stereo fields, disconnected/connect/loading/
active/cinematic legs, UI fullscreen/catcher refresh, console,
debug graph, EndFrame last), real QvmCgame owner with nested
activation for CG_UPDATESCREEN reentry, and a transcript
(enter/trap/ret/screen) for trap-order tests. Signature
additions recorded: client CgameState/ScreenCall/ScreenFacts/
ScreenState/StereoFrame, core cgame/parse_entities/command_argv/
glconfig fields, settings active_action/debug_graph/time_graph/
memory_remaining; runtime CgameCall/CgameEvent/CgameGuest/
CgameTrapSink/CgameTrapStep/QvmCgame/trap_name, RetainedServices
cgame_trap/screen_call/ui_is_fullscreen default methods, host
transcript/screen_facts and init/shutdown/console-command/key/
mouse/event-handling/update-screen/cgame-frame methods. No new
crossings; 310 seams, 97 retired. Size report-only.

Limitations, exact: retained-service trap bodies (cvars 8.1,
cinematics 8.1, botlib PC 8.2, filesystem/collision/renderer/
sound Phase 9) route to RetainedServices::cgame_trap and drop
with C bad-trap wording if unimplemented, never silent zero;
console-command execution queues Request::RunCommand for 8.1;
Mumble/VoIP first-snapshot hooks 8.3; demo feeding/timedemo
accounting and full frame order M6.5; glconfig supplied as host
bytes for the flip binder to fill; prediction movement stays in
the cgame guest, host supplies snapshot/usercmd/time; real pack
cgame QVM beside the Rust host is flip evidence (M7), here fake
guest plus synthetic QVM nested-updatescreen test plus product
qvm-traps transcript are separate evidence, not conflated.

Checks run:

- fmt pass; full cargo test 692 passed, 0 failed, 4 ignored
  (M6.5/M6.6 plus pre-existing). New tests: first-snapshot/
  cgame-time, usercmd/parse-entity bounds, screen order by
  state, lifecycle, math, synthetic QVM nested CG_UPDATESCREEN
  (traps [17,17], outer returns 42), host M6.4 acceptance test
  un-ignored (trap order init [15,50,49], draw
  [51,52,54,55,53,7] then 17, two DrawActiveFrame enters,
  server-command argv, gamestate guest image, shutdown).
- Clippy client+runtime+host-native --all-targets -D warnings:
  pass. Guardrails source: pass, 310/97. remote-clients
  negative: 17 legs, stub and 11/11 faults. qvm-traps table
  tests: 5 pass.
- Review triggers vs cl_cgame.c: 17 findings, reviewed as
  behavior naming (first_snapshot/set_cgame_time) and output
  shape.
- Full sanity: clean. `git diff --check`: pass.
- B3 on GCP instance-20261221-044228, checkout
  ~/idtech3-client-host-check at 55e6f42: product build pass,
  wasm 2,853,009 / JS 228,353 report-only (branch artifact
  output still prints old budget wording, numbers only used);
  artifact guardrails pass; menu smoke pass (screenshot
  harness/out/smoke.jpg 82,796 bytes, non-black 0.104); map
  smoke aggressor pass (100,363 bytes, non-black 0.821);
  network-schedule --negative-test pass, six faults caught,
  prediction misses 15 during impairment, 0 after drain;
  qvm-traps cgame transcript --debug --repeat 2 pass
  (36,538 lines, 36,388 traps, 56 unique, 37 reentrant,
  determinism identical sha256 368cd372d47f11a4);
  renderer-scenes --negative-test pass (56/56 golden pictures);
  bot-match --negative-test pass (deterministic rerun, four
  faults noticed).
- Corpus on GCP at 55e6f42: S1-S7 pass; S8 synthvm fails only
  known virtual-clock subcheck (max delta 20ms < 130ms). No
  corpus/golden changes.

Next: M6.5 frame ordering and lifecycle. Ready for audit.

Arbiter verdict (2026-12-24): M6.4 accepted. Audit PASS WITH PUNCH
LIST at 3885f84. Flip must implement retained-service traps through
binder and fill glconfig from real renderer config; real pack cgame
beside Rust host is M7 evidence. M6.5 starts.

## M6.5 Frame and lifecycle (2026-12-24)

Fill beside the product: domain lifecycle in
rust/client/src/lifecycle.rs (Lifecycle/LifecycleCall ordered
values, owners per variant: UI/console/cinematic 8.1, VoIP/Mumble
8.3, AVI 8.4, renderer/sound/input Phase 9), runtime frame
coordinator in ClientHost::frame_with_server. Com_Frame order
(common.c:3290): input poll, event-loop intake, Rust server frame
leg, second intake, CL_Frame (cl_main.c:2981): menu/AVI head,
timeout, sendcmd, resend, cgame time, screen, audio, voice,
cinematic, console, framecount. Init/shutdown banners and order
(cl_main.c:3558,3783,1212), disconnect/drop-to-menu retained order
around packet disconnect (1393), map loading local/remote/dedicated
(1288), local server start/stop with map-loading first, vid/snd
restart order with filesystem-conditional early return (1944,2030),
error-drop as effects/requests with server-crashed wording
(common.c:324), no longjmp. Cinematic send gate from M6.3 punch:
ready_to_send_packet and write_packet both refuse while cinematic
(cl_input.c:677,754). Raising work (LoadMap/LocalServer/restart)
rides Request values; lifecycle transcript records performed order.
Signature additions: client Lifecycle/LifecycleCall, Effect::Lifecycle,
core lifecycle field; runtime RetainedServices::lifecycle_call,
lifecycle_transcript, client_init/shutdown/drop_to_menu/error_drop/
map_loading/local_server/vid_restart/snd_restart, frame(msec,now,paks)
and frame_with_server replacing frame(FrameArgs). No new crossings;
310 seams, 97 retired. Size report-only.

Limitations, exact: retained bodies stay with owners above;
userinfo-change leg and cvar registration are 8.1 plain values;
demo feeding stays feed_demo host method, frame does not read files;
real pack cgame beside Rust host and flipped frame remain M7.

Checks run:

- fmt pass; full cargo test 696 passed, 0 failed, 3 ignored
  (M6.6 plus pre-existing). New tests: lifecycle init/shutdown/
  map-loading/restart/error-drop domain tests, host M6.5 acceptance
  un-ignored (menu tail order, listen server frame leg, map change,
  restart requests, error drop, demo/cinematic send gate).
- Clippy client+runtime+host-native --all-targets -D warnings pass.
  Guardrails source pass 310/97. remote-clients negative 17 legs,
  stub and 11/11 faults. Full sanity clean. git diff --check pass.
- B3 on GCP instance-20261221-044228, checkout
  ~/idtech3-client-host-check at 7d0f5d4: product build pass,
  wasm 2,853,009 / JS 228,353 report-only (branch artifact output
  still prints old budget wording, numbers only used); artifact
  guardrails pass (189 exported, 121 imported, 445 host imports);
  menu smoke pass (82,847 bytes, non-black 0.105); map smoke
  aggressor pass (102,560 bytes, non-black 0.821);
  network-schedule --negative-test pass, six faults caught.
- Corpus on GCP at 7d0f5d4, v3 goldens: S1 demo, S2 ffa,
  S3 ffa-shouse, S4 ctf, S5 lifecycle, S6 netsched, S7 scenes
  pass; S8 synthvm fails only known virtual-clock subcheck
  (max delta 18ms < 130ms), qvm-opcodes pass. No corpus/golden
  changes.

Next: M6.6 assembled dry run. Ready for audit.

Arbiter verdict (2026-12-24): M6.5 accepted. Audit PASS WITH PUNCH
LIST at 414f679. Flip punch: monotonic realtime contract or domain
accumulation; auto-record demo start/stop named/wired; dead lifecycle
variants emitted or deleted. M6.6 starts.

## M6.6 Assembled dry run (2026-12-24)

Gate: harness/checks/assembled-client (check.json roots
idt3-runtime/client/server/netcode/host-native, expires
2027-06-30, sweep --negative-test; README; check.py; drive.rs).
Four-point record: (1) C behavior: connect squeeze
(cl_main.c CL_CheckForResend + net_chan.c:510 Huff_Compress
offset 12), challenge/connect/gamestate/snapshot/usercmd flow
(cl_main.c, cl_parse.c, cl_input.c), pure refusal
(sv_client.c SV_VerifyPaks_f), packet-external refusal
(sv_client.c:1142,1174 BASEGAME/NUM_ID_PAKS, BASETA/NUM_TA_PAKS),
demo record/playback (cl_main.c demo legs), cgame init/draw and
server-command polling (cl_cgame.c). (2) Old shape: remote-clients
scripted protocol clients against the Rust server; client-host
unit tests with fake transport/cgame; no full ClientHost family
against ServerHost, so client/server framing disagreements were
invisible. (3) New shape: one local + four remote full
runtime::ClientHost instances (fake retained services/input,
fake cgame guests, real pack cgame for the local client with
--assets) plus two bot seats against runtime::ServerHost, one
deterministic scenario family per transport (in-memory and
native UDP loopback through a driver impairment proxy), virtual
clock, named impairment (delay/duplicate/reorder/dropped
redundant usercmd), reconnect, pure refusal, packet-external
refusal, demo record/playback with final-state hash match;
optional real qagame init/run-frame and real pack-demo replay
ledger. Eleven required legs, case-volume floors from the clean
run (clients 10, scenarios 2, datagrams/delivered 1200,
dropped 2, duplicated 4, reordered 6, delayed 6, frames 150,
snapshots 600, usercmds 500), deterministic rerun ledger
compared byte for byte. (4) Evidence: positive clean runs
below; negative stub plus 10 faults (local, sequencing,
impairment, bots, reconnect, pure, packet-external-paks, demo,
udp, qvm) each spoil an input/schedule/fact and are caught.
No corpus session, no golden; demo hashes are printed ledger
values, not compared goldens. Size report-only.

Defect found by the assembled run and fixed in 5bd63e1: the
Rust client Huffman-packed the whole `connect "..."` text,
while C squeezes past offset 12 (marker + `connect ` raw, only
the quoted userinfo packed) and the server decompresses past
the same twelve bytes. Every Rust-client connect was a bad
connectionless packet to the Rust server. Unit test updated to
the C framing; assembled legs then pass on both transports.

Punch items: demo hash ledger captured with --assets (below),
Rust-derived regression values, not C-derived and not goldens;
snapshot total 11,748 still matches the snapshot-codec C-driver
total. Packet-external leg runs assembled through the real
client download state and server refusal wording for
baseq3/pak0.pk3 and missionpack/pak2.pk3, modeling C
BASEGAME/BASETA intake facts crates-natively; it does not
execute the C shim, and the product binder currently
substitutes baseoa for the game directory
(binder/src/server_host.rs), a divergence named for the
arbiter. Product-scenario closure remains a follow-up.

Limitations, exact: retained-service bodies stay with owners
(8.1/8.3/8.4/Phase 9); fake services answer cgame service
traps 0, so real-cgame evidence is guest execution/trap order
(83,364 transcript events), not flipped rendering/HUD. Server
game is the permissive fake except the real-qagame
init/run-frame leg; bot seats are allocated seats with
bot-frame calls, not botlib thinking (8.2). UDP remotes are
loopback sockets presented Remote to the client domain so the
challenge path runs; impairment determinism comes from the
driver proxy. This VM refuses UDP sendto (EPERM): the UDP leg
fails loudly locally and passes on GCP; never skipped into a
pass. Remaining ignored tests: server_host traps M3.12
transcript fixture and server frame M3.6 ledger entity set,
both pre-existing with reasons in place; the M6.6 runtime
acceptance test is un-ignored and pins the check contract.

Checks run:

- B0 local: fmt pass; full cargo test 697 passed, 0 failed,
  2 ignored; clippy client+runtime+host-native --all-targets
  -D warnings pass; guardrails source pass (310 seams, 97
  retired, assembled-client in checks-have-teeth); full sanity
  clean; git diff --check pass. Local assembled run: memory
  family all legs pass, UDP leg fails EPERM as named above.
- Assembled on GCP instance-20261221-044228 at 7269f4b,
  --negative-test --assets dist/baseoa: 11 legs pass,
  deterministic rerun identical, stub and 10/10 faults caught.
  Ledger per transport identical: datagrams/delivered 854,
  dropped 1, duplicated 2, reordered 3, delayed 3, frames 83,
  snapshots 407, usercmds 389, demo 375 bytes hash
  fc20a3d519bc8092 both families. Real qagame located=1.
  Real demos (10): snapshots 11,748 total, zero errors, hashes
  demo088-test1 e1e7db3d048b68df, flyby_compromise
  895793ddaf459b64, flyby_hydronex 06b2749cbba32d9d,
  flyby_oa_dm3 47399fcd57e61fad, flyby_oaspirit
  745b5243f4094934, flyby_suspended 40e9f79402680b59,
  stress_bases3 8e2bd5510c015ce1, stress_q3dm6ishv2
  7ce3702634460260, stress_sago 4ec817dca137657f,
  stress_schism 7129ac8c05af38bc.
- B3 on GCP at 4a8230e: product build pass, wasm 2,853,009 /
  JS 228,353 report-only (branch artifact output still prints
  old budget wording, numbers only used); artifact guardrails
  pass (189 exported, 121 imported, 445 host imports); menu
  smoke pass (82,908 bytes, non-black 0.104); map smoke
  aggressor pass (102,495 bytes, non-black 0.821);
  remote-clients, connectionless, pure-clients,
  download-requests negative pass; network-schedule negative
  pass (six faults, 15 prediction misses during impairment, 0
  after drain); snapshot-codec negative pass; qvm-traps table
  5 pass.
  qvm-traps cgame transcript --debug --repeat 2 pass
  (determinism identical sha256 368cd372d47f11a4).
- Corpus on GCP at 4a8230e, v3 goldens: S1 demo, S2 ffa,
  S3 ffa-shouse, S4 ctf, S5 lifecycle, S6 netsched, S7 scenes
  pass; S8 synthvm fails only known virtual-clock subcheck
  (max delta 18ms < 130ms). No corpus/golden changes.

Next: M6.6/M6 audit. After M6 acceptance, M7.1 flip behind a
build flag, then stop for Ryan flip verdict. Ready for audit.

Arbiter verdict (2026-12-24): M6.6 and M6 accepted. Milestone audit
PASS WITH PUNCH LIST at aeec309. M7.1 early items: merge main (size
report-only guardrails), fix binder baseoa game-dir substitution +
tighten shim test, retained-service traps through binder, glconfig
real config, C-derived usercmd fixture, realtime/auto-record/dead
lifecycle variants, real pack cgame/HUD/prediction flip evidence.
Stop for Ryan flip verdict after M7.1.

## M7.1 flip behind IDT3_RUST_CLIENT (2026-12-25)

Rust client host is authoritative behind the build flag (default
OFF): binder client host, cl_rust shim, retained C services linked
until M7.3. Early items landed: main merge (size report-only),
binder baseoa->baseq3 fix with tightened shim test [gate],
retained-service traps through binder (milliseconds, memory, key,
math delegate to retained C/libm), real glconfig, C-derived
usercmd fixture (caught missing clc_EOF), realtime accumulation,
auto-record, dead lifecycle variants emitted, WalkDemoExt shim
walk. Corpus bring-up defects fixed in C order: snapshot parse
overwriting prediction serverTime, gamestate clear-state, demo
feed at CL_SetCGameTime point, snapshot/configstring/browser
mirrors, CG_INIT sequence args, primed usercmd serverTime zero,
cp + three writes after CL_InitCGame only, retained
CL_FirstSnapshot leg (RNG reseed, activeAction), CG_INIT console
prints preserved through reentrant answers. Dedicated mode never
starts the Rust client host. Uncalled browser entry deleted;
mirror into retained server arrays is the browser read.

Evidence on GCP instance-20261221-044228, golden pack
be71a6f9: flag-on tip 143b74e build pass, wasm 3,050,430 /
JS 228,353 report-only; menu/map/timedemo smoke pass; corpus
S1-S7 pass, S8 fails only known virtual-clock stall subcheck
(max delta 18ms < 130ms). Flag-off tip fec9aad build pass,
wasm 2,853,644 / JS 228,353; smoke pass; corpus S1-S7 pass,
S8 known only. Checks pass with --negative-test: remote-clients,
connectionless, pure-clients, download-requests, status-table,
network-schedule, snapshot-codec, bot-match (flag-off dist);
assembled-client at 2c756f8 with --assets, 11 legs, stub and
faults caught ([gate] settle window keeps frame volume floor
after cp ordering activated clients sooner; floor unchanged).
Local: cargo test 702 passed, 0 failed, 2 ignored; clippy
client+runtime+host-native --all-targets -D warnings pass; fmt
pass; guardrails source pass (328 seams, 97 retired); sanity
clean. Linker map flag-on: 7 idt3_rs_client_* entries and 11
idt3_c_client_* services, matching the 18 flip crossings in
seams.toml with owners (Phase 9 / 8.1). Screenshots left/right
menu/map/demo in harness/out/m71/shot-{off,on}-{menu,map,demo}.jpg
(bot/status visual is map HUD plus corpus bot-match/lifecycle
ledgers; no bot/status screenshot route in smoke harness).

Limitations named: settings/pak-facts refresh partial (download
list/missing files default), endpoint table ring eviction at
8192, VoIP capture service no-op (8.3), file-effect failures not
fed back to domain, demo EOF terminal state and next-demo routes
retained, input bindings not transferred (key traps delegate to
retained Key_*), explicit SCR_UpdateScreen outside CL_Frame uses
retained path on mirrored state, reentrancy of answer/LoadLevel
proven only by corpus behavior. Pure/download/rcon/reconnect
covered by pure-clients/download-requests/connectionless checks
and corpus; dedicated UDP and browser callback by
remote-clients/assembled-client crates-native legs.

Next: independent M7.1 audit, then stop for Ryan flip verdict.
No default-on, deletion, or campaign merge before that verdict.

Arbiter audit (2026-12-25): FAIL for flip/default-on, accept
M7.1 behind-flag evidence. Must-fix before Ryan flip verdict:
silent error drops (CG_ERROR/bad traps return 0), cannot-raise
claim false (answer calls CL_InitCGame, service traps can
Com_Error, aliased Dispatch reentry), double-authority legs
(startup already-defined spam, disconnect/shutdown, vid/snd
restart twice, key two-key/msec loss, joystick never reaches
Rust, cgame console argv stale, ping/status bypass), settings
never supplied (challenge, master servers, authorize/MOTD,
rconAddress, globalservers args, connect -4/-6, joystick/mouse
accel, gamename/protocol hardcoded), pak download list empty
so missing paks never download, browser favorites overwritten,
endpoint identity collapse/ring reuse consequence, demo EOF/
nextdemo, seam multiplexing owners, bot/status screenshots
missing. Gate settle window re-proven: activation asserted at
original 40-tick bound before settle, floor unchanged.
Build flag env now explicit ON/OFF.

Arbiter decision (2026-12-25): behind-flag evidence accepted;
flip verdict withheld. The must-fix list is in-scope M7.1
behavior, not a waiver menu for Ryan. M7.1b fixes it, records
fresh evidence, and re-audits. Only a PASS/PASS WITH PUNCH LIST
that leaves no flip-blocking defect stops for Ryan flip verdict.

## M7.1b must-fix slice (2026-12-25)

Fixes per audit item, all behind IDT3_RUST_CLIENT (default OFF),
no C deletion, no merge. Commits 28e10da..9831521 on
client-host-campaign; evidence tip c747a46 (9831521 is a seams
comment only).

1. Silent error drops: typed Effect::Error{code,reason}; CG_ERROR
   and bad traps fault in dispatch, binder sets a pending
   Com_Error raised by vm_rust.c after the trap handler returns
   and before the guest resumes. Runtime test
   m71b_trap_faults_and_catcher_deferred pins exact wording.
2. Cannot-raise: ordered host actions settle in C after the Rust
   entry returns (LoadLevel CL_InitCGame, draw, requests, sends,
   file effects); synchronous Rust-to-C calls run under
   Com_CaptureError (common.c) and return code/message instead of
   longjmping through Rust; dead guest-call crossings deleted.
   Mirror applied once before actions; nested settles mirror
   their own newer answers (an outer final mirror reverted
   nested state and broke S1/S2/S7). Draw no longer forces
   CA_ACTIVE; first snapshot owns primed->active.
3. Double authority: retained CL_Init_C first, then Rust-owned
   command handlers replaced (no already-defined spam, no second
   init banner); disconnect/shutdown/vid/snd single-owner with
   retained head/tail primitives and FS-conditional-restart
   resume; key argv key/time facts reach Rust two-key/msec;
   joystick events route to Rust; cgame console argv fresh at
   CL_GameCommand; ping/serverstatus and UI LAN traps route to
   Rust browser; CG_KEY_SETCATCHER retained leg runs in deferred
   mode; GUID connect/disconnect legs restored.
4. Settings supplied as boundary facts: per-connect client and
   MOTD challenges drawn once at connect (not per refresh, which
   consumed the seeded rand stream), master servers, authorize/
   MOTD names/ports/cdkey/anonymous/renderer/version, rconAddress
   endpoint, globalservers argv, connect -4/-6 with C wording,
   joystick/mouse-accel cvars, gamename/protocol/legacy from
   cvars. Demo timing facts refreshed at frame/feed entries;
   full refresh no longer runs on demo-feed resume.
5. Pak downloads: InstallPurePaks installs server referenced
   paks, deferred InitDownloads resumes with FS_ComparePaks
   missing/download lists, deferred NextDownload resumes after
   rename with fresh FS_CompareZipChecksum fact, create-failure
   feedback resumes domain. Product flipped missing-pak scenario
   still not run end-to-end (named limitation below).
6. Browser favorites: seeded from retained cache before any
   mirror, UI LAN add/remove/ping/status route to Rust, mirror
   only after seed; domain test
   m71b_seeded_favorites_ping_status_nextdemo. Product cache
   save roundtrip not separately run (named limitation).
7. Endpoint identity: exact type/address/port/scope identity,
   only exact localhost canonicalizes to loopback, generation-
   encoded ids so ring eviction makes stale ids unknown instead
   of aliasing a live endpoint.
8. Demo EOF/nextdemo: nextdemo clears and executes after
   disconnect, demo loop, truncated/oversize wording, first-
   frame skip, demo_playing set before gamestate feed.
9. Seams: per-service-code and per-trap owner table in
   seams.toml (8.1/8.3/8.4/Phase 9; traps 8.1/8.2/Phase 9),
   error contract recorded, 16 flip crossings. Flag-on linker
   map carries exactly the 7 idt3_rs_client_* entries and 9
   idt3_c_client_* services; flag-off map carries none.
10. Screenshots: [gate] ec9a260 bot/status route with four-point
    record; negative run with addbot lines removed fails the
    route assertions (console missing all four bots, exit 1).
    Ten shots in harness/out/m71/shot-{off,on}-{menu,map,bots,
    status,demo}.jpg, visually inspected: scoreboard lists
    Penguin/Angelyss/UnnamedPlayer/Beret/Sarge both flags,
    status console shows map aggressor and five seat rows.
    Pair diffs (mean abs, fraction >16): menu 1.344/0.0012,
    map 1.923/0.0307, bots 0.117/0.0006, status 0.259/0.0014,
    demo byte-identical.

Evidence on GCP instance-20261221-044228 at c747a46, golden
pack be71a6f9, corpus v3 goldens: flag-on build pass, wasm
3,118,174 / JS 228,353 report-only; flag-off build pass, wasm
2,853,784 / JS 228,353. Both flags: menu/map/timedemo/bot-status
smoke pass; corpus S1-S7 pass; S8 summary golden same, fails
only the known virtual-clock stall subcheck (max delta 18ms <
130ms). Checks pass with --negative-test: remote-clients (17
legs, stub and 11 faults caught), connectionless, pure-clients,
download-requests, status-table, network-schedule,
snapshot-codec, bot-match; assembled-client --assets dist/baseoa
11 legs, deterministic rerun identical, stub and 10 faults
caught, per-family ledger datagrams/delivered 902, frames 86,
snapshots 422, usercmds 395, demo hash fc20a3d519bc8092, demo
ledger 10 demos / 11,748 snapshots / 0 errors. Artifact
guardrails pass with reference map built (size report only).
Local: cargo test 704 passed, 0 failed, 2 ignored; clippy
client+runtime+host-native --all-targets -D warnings pass; fmt
pass; guardrails source pass (326 seams, 97 retired); sanity
clean; diff check clean. Dedicated mode never starts the Rust
client; dedicated UDP and browser callback covered by
remote-clients/assembled-client crates-native legs on GCP (this
VM UDP sendto EPERM is a named limitation, not a pass).

Remaining limitations named for re-audit: product flipped
missing-pak download scenario and browser cache save roundtrip
not run end-to-end in the product build (domain/checks cover
the legs); VoIP capture no-op (8.3); input bindings not
transferred (retained Key_* is the 8.1 adapter); endpoint
table still capped at 8192 with generation invalidation;
file-create failure classification by path heuristic in settle.

Next: independent M7.1b re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.

## M7.1c re-audit defect fixes (2026-12-25)

Independent re-audit of M7.1b at 1d431a3 returned FAIL for the
flip verdict with ten flip-blocking defect clusters. M7.1c fixes
them in f168663, 97d0752, 4183d96, aa8a778, 708695f:

1. Vid-restart cp: service 93 no longer builds cp text from
   retained cl.serverId; resume 19 queues cp through domain
   pure judgment with real server_id, and the mirror carries
   server_id into cl.serverId. CL_SendPureChecksums shape
   restored exactly (cl_main.c:1914): cp is always sent and the
   server judges the report; the client never self-disconnects
   on its own judgment. An intermediate self-disconnect shape
   broke S8 demo/live cgame frames (synthetic cgame pak facts
   judge bad) and was replaced with the C shape.
2. Systeminfo retained leg: domain emits ordered SystemInfo
   lifecycle (service 102); shim writes the CS_SYSTEMINFO slot,
   calls retained CL_SystemInfoChanged (cl_parse.c:343), and
   captures cl_oldGame for disconnect restore
   (cl_parse.c:539-543). fs_game/sv_pure/pmove/server-created
   cvars, cheat state and cl_connectedToPureServer now reach
   the retained store. Invalid fs_game warning prints once,
   from the retained leg.
3. Connect/disconnect completeness: bad-address connect runs
   full drop-to-menu legs before the Bad server address line;
   connect_to/timeout use drop-to-menu head/tail in C order
   (MOTD, clear message, CL_Disconnect); local server kill on
   every connect (cl_main.c:1748-1752) plus ui_singlePlayerActive
   and Key_SetCatcher(0) legs; disconnect command is the
   CL_Disconnect_f shape (cinematic stop, ui_singlePlayerActive,
   ERR_DISCONNECT with local-server shutdown and flush memory);
   connect argv is captured before SV_Frame, which tokenizes
   another command and clobbers Cmd_Argv (probe found usage:
   connect after the kill leg). Challenge rand order matches C:
   MOTD challenge first, client challenge only for non-local
   after resolve.
4. Browser seed: length-prefixed fields in a growing buffer
   (no 1 MiB snprintf overflow, no pipe corruption),
   unresolvable cached entries kept with display identity,
   re-seed after first seed is a no-op so discovered globals
   and unsaved favorites survive, mirror change detection
   includes punkbuster/needpass.
5. Pending error: a direct Com_Error supersedes and clears
   any captured pending error, so it cannot fire stale in a
   later settle or trap.
6. Trap 62: retained Key_SetCatcher rides as ordered service
   103 action in defer mode, never a synchronous call under
   dispatch (Key_ClearStates re-enters CL_KeyEvent). Mirror
   actions (configstrings, browser, snapshot payload,
   first-snapshot) ride before step actions, so they cannot
   execute stale after nested settles and first-snapshot
   precedes first draw.
7. Demo: second demo command only when the file is still open
   and playing (EOF during priming no longer resurrects a
   file-less demo); truncated demo prints once (domain);
   explicit .dm_<protocol> extension follows CL_PlayDemo_f
   (cl_main.c:1099-1133).
8. Downloads: create-failure classification by domain state
   (command 26), remaining append/close actions for the failed
   file are skipped in settle so append cannot recreate it
   after stopdl; cl_downloadName/Size/Count/Time maintained
   (service 104); checksum temp path cleared at InitDownloads.
   HTTP redirect: USE_HTTP is OFF in the Emscripten product
   build (engine/cmake/platforms/emscripten.cmake:16), so the
   UDP path is the product C behavior; no HTTP leg is missing
   in this build.
9. Silent drops: pure cp always sent (above); send-dest
   resolve failure prints a warning; unknown/evicted endpoint
   send prints a developer line; cl_motdString set from the
   MOTD response via SetCvar.
10. Rcon: configured rconAddress endpoint is never overwritten
    by the connected server and is re-resolved on refresh;
    failed resolve clears it. Endpoint scope now rides the
    binder endpoint facts, so scope-distinct IPv6 endpoints do
    not collapse in domain matching.

Evidence on GCP instance-20261221-044228, golden pack be71a6f9,
corpus v3: flag-on at f168663 then 4183d96 (pure cp shape) then
708695f (connect argv capture; build, probes, map smoke,
artifact guardrails rerun at tip). Flag-on wasm 3,122,533 / JS
228,353 report-only; flag-off at f168663 wasm 2,853,794 / JS
228,353. Both flags menu/map/timedemo/bot-status smoke pass;
corpus S1-S7 pass both flags; S8 fails only the known
virtual-clock stall subcheck (max delta 18ms) both flags, demo
RNG/sound leg passes flag-on at 4183d96. Checks pass with
--negative-test at f168663: remote-clients, connectionless,
pure-clients, download-requests, status-table,
network-schedule, snapshot-codec, bot-match, assembled-client
--assets. Artifact guardrails pass. Product probes flag-on at
708695f pass: vid_restart in map (no cp 0, no pure refusal),
disconnect command shuts down the local server (Server
Shutdown (Server disconnected)), bad-address connect while in
map prints Bad server address after full disconnect legs.
Screenshots harness/out/m71/shot-{off,on}-{menu,map,bots,
status,demo}.jpg, 800x600, visually inspected; pair diffs
(mean abs / fraction >16): menu 0.975/0.0002, map
1.839/0.0278, bots 0.116/0.0006, status 0.260/0.0014, demo
byte-identical. Linker map flag-on: 7 idt3_rs_client_*
entries and 9 idt3_c_client_* services (16 flip crossings,
owners in seams.toml incl. services 102/103/104); flag-off
none. Local: cargo test 704 passed, 0 failed, 2 ignored;
clippy workspace --all-targets -D warnings pass; fmt pass;
guardrails source pass (326 seams, 97 retired); diff check
clean. Dedicated mode never starts the Rust client; this VM
UDP sendto EPERM remains a named limitation, UDP legs run on
GCP.

Remaining limitations named for re-audit: product flipped
missing-pak download and browser cache save/load roundtrip
still not run end-to-end in the product build (domain, checks
and probes cover the legs; no product server with a pak the
client lacks was staged); VoIP capture/cleanup no-op (8.3);
input bindings not transferred (retained Key_* is the 8.1
adapter); endpoint table capped at 8192 with generation
invalidation and linear scan; settings refresh cadence
(command/input/every 30 frames) can read facts up to 30
frames old on packet/trap legs.

Next: independent M7.1c re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.

## M7.1d re-audit residual fixes (2026-12-25)

Independent M7.1c re-audit at fd6742f returned FAIL with six
flip-blocking residuals. M7.1d fixes them in d1a3fd7:

1. Connectionless cp 0: runtime no longer queues cp on
   connectionless packets; C sends pure checksums only from
   CL_DownloadsComplete and vid-restart (cl_main.c:1914,2003,
   2161). Runtime test now asserts no cp on a connectionless
   print packet on a pure server.
2. oldGame restore: DisconnectTail service 91 performs
   CL_OldGame (cl_main.c:1372,1492) and consumes
   noGameRestart, so connect-internal, timeout and demo drops
   restore fs_game where C CL_Disconnect does and the flag no
   longer leaks into the next session. Service 102 does not
   re-append an identical systeminfo slot and captures
   cl_oldGame only when fs_game actually changed. Timeout
   honors the paused fact (cl_main.c:2919).
3. Connect/reconnect: usage error returns in the shim before
   any side effect; bad-address connect runs the MOTD leg,
   full disconnect legs and Bad server address, with no
   catcher-clear or cl_currentServerAddress (answer value
   gates those legs); MOTD challenge is drawn only when
   cl_motd is on and MOTD resolve succeeds (cl_main.c:
   1540-1558); reconnect args (with -4/-6) are saved before
   resolve, and reconnect reruns connect with the saved args
   through the command buffer (cl_main.c:1694-1701), empty
   args return at once.
4. Browser seed-once in the shim: LAN_LoadCachedServers runs
   only on first seed, so UI cache reload cannot overwrite
   retained arrays under the authoritative Rust state. Seed
   carries raw netadr hex; mirror service 86 reconstructs it,
   so save/reload preserves address identity even when the
   display name no longer resolves.
5. Demo: supported explicit extension with missing file
   errors immediately (cl_main.c:1111-1140); walk Not found
   prints match CL_WalkDemoExt (first two tries silent);
   post-priming second call also requires the same demo name;
   negative record length other than -1 is truncated +
   completed, not ERR_DROP (cl_main.c:978-983); demo arg is
   copied before disconnect.
6. Rcon: rcon_endpoint is cls.rconAddress, the last rcon
   target used for print/echo acceptance (cl_main.c:1908,
   2804,2825). Refresh no longer resolves rconAddress into
   it; command 6 resolves rconAddress per use when
   disconnected, failed resolve still sends to the bad
   address (endpoint 0) and records it, empty rconAddress
   prints must-connect even with a previous target.

Evidence on GCP instance-20261221-044228 at d1a3fd7, golden
pack be71a6f9, corpus v3, single tip both flags: flag-on wasm
3,126,572 / JS 228,353 report-only; flag-off build pass.
Both flags menu/map/timedemo/bot-status smoke pass; corpus
S1-S7 pass both flags; S8 fails only the known virtual-clock
stall subcheck both flags (max delta 18ms on, 17ms off),
summary golden same. Checks pass with --negative-test:
remote-clients, connectionless, pure-clients,
download-requests, status-table, network-schedule,
snapshot-codec, bot-match, assembled-client --assets.
Artifact guardrails pass. Product probes flag-on pass:
vid_restart in map, disconnect command local-server
shutdown, bad-address connect while in map. Screenshots
harness/out/m71/shot-{off,on}-{menu,map,bots,status,demo}.jpg
800x600 inspected; pair diffs (mean abs / fraction >16):
menu 0.625/0.0002, map 1.961/0.0288, bots 0.116/0.0006,
status 0.260/0.0014, demo byte-identical. Linker map flag-on
7 idt3_rs_client_* entries + 9 idt3_c_client_* services;
flag-off none. Local: cargo test 704 passed, 0 failed, 2
ignored; clippy workspace --all-targets -D warnings pass;
fmt pass; guardrails source pass (326 seams, 97 retired);
sanity clean; diff check clean.

Remaining limitations named for re-audit: product flipped
missing-pak download and browser cache save/load roundtrip
still not run end-to-end in the product build; VoIP
capture/cleanup no-op (8.3); input bindings not transferred
(retained Key_* 8.1 adapter); endpoint table capped 8192
with generation invalidation; settings refresh cadence can
read facts up to 30 frames old on packet/trap legs; mirror
prepend and download-cvar/snapshot actions ride trap settles.

Next: independent M7.1d re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.

## M7.1e re-audit residual fixes (2026-12-25)

Independent M7.1d re-audit at 4e0249b returned FAIL with six
flip-blocking residuals. M7.1e fixes them in 76ad07c:

1. Timeout pause gate: paused fact is cl_paused && sv_paused
   (cl_main.c:2919), so remote cl_paused alone no longer
   suppresses timeout.
2. oldGame: DisconnectTail restores with checksum feed 0
   (clc wiped before CL_OldGame in C, cl_main.c:1372-1380,
   1465-1495); capture only on gamestate systeminfo
   (capture_old_game flag through service 102), not cs
   updates; CL_Disconnect wrapper post-leg removed so
   noGameRestart cannot be defeated re-entrantly.
3. MOTD/GUID: MOTD resolve failure clears stale facts and
   challenge and blocks host retry send (cl_main.c:
   1540-1558); connect GUID leg runs in the shim after settle
   (disconnect legs first), so server-uniq GUID survives
   (cl_main.c:1752-1774).
4. Browser seed-once resets on CL_Init, so a fresh Rust host
   after game restart is seeded from cache again; UI reload
   within one init remains suppressed.
5. Demo walk Not found prints match CL_WalkDemoExt (only the
   legacy try is silent; current-protocol failure prints);
   negative record length prints Demo file was truncated.
   before completing.
6. Rcon: password-empty check precedes rconAddress resolve
   overwrite in the binder; demo-playback rcon sends to the
   bad/zero target and records it without must-connect print.
   Command 27 named IDT3_CMD_RECONNECT_ARGS in cl_rust.h and
   seams.toml; browser mirror blob includes raw_adr.

Evidence on GCP instance-20261221-044228 at 76ad07c, golden
pack be71a6f9, corpus v3, single tip both flags: flag-on
wasm 3,126,765 / JS 228,353 report-only; flag-off wasm
2,853,794 / JS 228,353. Both flags menu/map/timedemo/
bot-status smoke pass; corpus S1-S7 pass both flags; S8
fails only known virtual-clock stall (max delta 18ms both
flags), summary golden same. Checks pass with
--negative-test: remote-clients, connectionless,
pure-clients, download-requests, status-table,
network-schedule, snapshot-codec, bot-match,
assembled-client --assets. Artifact guardrails pass.
Product probes flag-on pass (vid_restart, disconnect,
bad-address). Screenshots harness/out/m71/shot-{off,on}-
{menu,map,bots,status,demo}.jpg 800x600 inspected; pair
diffs (mean abs / fraction >16): menu 0.310/0.0001, map
1.835/0.0279, bots 0.116/0.0006, status 0.260/0.0014, demo
byte-identical. Local: cargo test 704/0/2, clippy workspace
--all-targets -D warnings, fmt, guardrails source (326
seams, 97 retired), sanity clean, diff check clean.

Remaining limitations: product missing-pak download and
browser cache roundtrip unrun end-to-end; VoIP 8.3;
bindings 8.1; endpoint cap 8192; refresh cadence; mirror
prepend actions ride trap settles.

Next: independent M7.1e re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.

## M7.1f re-audit residual fixes (2026-12-25)

Independent M7.1e re-audit at e57a9fe returned FAIL with
three flip-blocking residuals. M7.1f fixes them in bd46d98:

1. Timeout pause gate reads cl_paused integer||modified via
   shim __cl_paused_check (CL_CheckPaused, cl_main.c:2944);
   modified clears on new snapshot mirror (cl_parse.c:227).
2. MOTD resolve failure also clears motd_endpoint, so an
   unsolicited motd packet from the old endpoint with empty
   challenge cannot set cl_motdString (C NA_BAD compare,
   cl_main.c:2469).
3. Demo walk is CL_WalkDemoExt shape (cl_main.c:995-1047):
   legacy try silent, current try skipped when equal, one
   Not found for the last name tried (including shared
   legacy/current protocol and com_protocol 0 dm_0), then
   demo_protocols tries with prints.

Evidence on GCP instance-20261221-044228 at bd46d98, golden
pack be71a6f9, corpus v3, single tip both flags: flag-on
wasm 3,126,351 / JS 228,353 report-only; flag-off wasm
2,853,794 / JS 228,353. Both flags menu/map/timedemo/
bot-status smoke pass; corpus S1-S7 pass both flags; S8
fails only known virtual-clock stall (18ms on, 17ms off).
Checks pass with --negative-test: remote-clients,
connectionless, pure-clients, download-requests,
status-table, network-schedule, snapshot-codec, bot-match,
assembled-client --assets. Artifact guardrails pass.
Product probes flag-on pass. Screenshots harness/out/m71/
shot-{off,on}-{menu,map,bots,status,demo}.jpg 800x600
inspected; pair diffs (mean abs / fraction >16): menu
1.020/0.0004, map 1.780/0.0279, bots 0.116/0.0006, status
0.260/0.0014, demo byte-identical. Local: cargo test
704/0/2, clippy, fmt, guardrails source (326 seams, 97
retired), sanity clean, diff check clean.

Remaining limitations: product missing-pak download and
browser cache roundtrip unrun end-to-end; VoIP 8.3;
bindings 8.1; endpoint cap 8192; refresh cadence; mirror
prepend actions ride trap settles; localhost connect packet
carries pre-connect GUID in userinfo until userinfo update.

Next: independent M7.1f re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.

## M7.1g re-audit residual fixes (2026-12-25)

Independent M7.1f re-audit at 4ae3e09 returned FAIL with
three flip-blocking residuals. M7.1g fixes them in 5f35f60:

1. cl_paused->modified clears on every snapshot parse via
   ordered service 105 (ClearPausedModified emitted at
   parse_snapshot entry, including invalid-delta snapshots,
   cl_parse.c:227), not on valid-snapshot mirror change.
   Read side uses the cl_paused extern pointer, not
   Cvar_Get, so CVAR_VM_CREATED is not stripped.
2. MOTD endpoint clear verified closed in M7.1f audit.
3. Unsupported-extension demo failure walks once: the
   stripped-name retry walk is the only walk; the full-name
   walk no longer reruns after it. Demo name buffer
   initialized for the legacy==current==0 print shape.
   Legacy/current in {67,66} C hang is not replicated; named
   limitation, waiver decision for Ryan if wanted.

Evidence on GCP instance-20261221-044228 at 5f35f60, golden
pack be71a6f9, corpus v3, single tip both flags: flag-on
wasm 3,126,595 / JS 228,353 report-only; flag-off wasm
2,853,794 / JS 228,353. Both flags menu/map/timedemo/
bot-status smoke pass; corpus S1-S7 pass both flags; S8
fails only known virtual-clock stall (18ms both flags).
Checks pass with --negative-test: remote-clients,
connectionless, pure-clients, download-requests,
status-table, network-schedule, snapshot-codec, bot-match,
assembled-client --assets. Artifact guardrails pass.
Product probes flag-on pass. Screenshots harness/out/m71/
shot-{off,on}-{menu,map,bots,status,demo}.jpg 800x600
inspected; pair diffs (mean abs / fraction >16): menu
0.922/0.0003, map 2.129/0.0309, bots 0.116/0.0006, status
0.260/0.0014, demo byte-identical. Local: cargo test
704/0/2, clippy, fmt, guardrails source (326 seams, 97
retired), sanity clean, diff check clean.

Remaining limitations: product missing-pak download and
browser cache roundtrip unrun end-to-end; VoIP 8.3;
bindings 8.1; endpoint cap 8192; refresh cadence; mirror
prepend actions ride trap settles; localhost GUID userinfo
transient; legacy/current protocol in {67,66} demo walk
does not replicate C hang.

Next: independent M7.1g re-audit. Only PASS/PASS WITH PUNCH
LIST with no flip-blocking defect stops for Ryan flip verdict.


## M7.1 flip-behind-flag acceptance (2026-12-25)

Independent M7.1g re-audit returned PASS WITH PUNCH LIST with
no flip-blocking defect. Arbiter accepts M7.1 behind
IDT3_RUST_CLIENT, default OFF, at evidence tip 5f35f60 and
progress tip 1fbcba6. The audit must-fix list is closed:
typed cgame/trap errors, cannot-raise ordered actions and
request/resume legs, single authority for flipped behavior,
real retained settings, missing-pak download path, browser
favorites preservation, generation-encoded endpoint identity,
demo EOF/nextdemo/walk shape, truthful seam owners and linker
agreement, and inspected bot/status screenshots.

Punch and limitations carried past the flip verdict: product
missing-pak download and browser cache save/load roundtrip
not run end-to-end against a staged product server; VoIP and
Mumble 8.3; input bindings retained 8.1 adapter; endpoint
table capped at 8192; settings refresh can read some facts
up to 30 frames old; mirror-prepend actions can ride trap
settles; localhost connect userinfo can carry the pre-connect
GUID until the following update; legacy/current protocol
67/66 demo walk does not replicate C's hang; S8 virtual-clock
remains known with threshold untouched.

Next: Ryan flip verdict. No default-on, C deletion, or
campaign merge before it.

## M7.2 Rust client by default: start (2026-12-25)

Ryan flip verdict, exact words: "Approve the flip: make the
Rust client default-on". M7.2 starts from 9f6892b (M7.1
accepted behind the flag, evidence tip 5f35f60, independent
PASS WITH PUNCH LIST, no flip-blocking defect).

The product default moves to the Rust client:
`engine/CMakeLists.txt` option `IDT3_RUST_CLIENT` defaults ON
and `tools/build.sh` defaults `IDT3_RUST_CLIENT=ON`. Those
are the only product default surfaces (`git grep
IDT3_RUST_CLIENT`); the C-renderer baseline and profile
builds take the CMake default, so they now pair their
variant with the Rust client. Explicit OFF stays buildable
(`-DIDT3_RUST_CLIENT=OFF`, `IDT3_RUST_CLIENT=OFF
./tools/build.sh`) until the deletion verdict. Current-
default wording updated in architecture, binder, and shim
comments; historical progress entries unchanged. The plan
M7.2 size-budget sentence is superseded: wasm/JS sizes are
report-only, never a gate or escalation (Ryan, 2026-12-24).

Next: full M7.2 acceptance evidence on the default build
(no flag forcing ON), then independent audit. No C
deletion, no merge before Ryan's deletion verdict.

## M7.2 default-on evidence (2026-12-25)

Commits: e182f88 default-on (CMake option and tools/build.sh
default ON, explicit OFF preserved), 02a3863 [gate] corpus
v3 test pin, afe57a9 UDP scenario test hardening. Evidence
on GCP instance-20261221-044228 checkout
~/idtech3-client-host-check, golden pack be71a6f9, corpus
v3, logs and screenshots under harness/out/m72/ there (shots
also copied to the local worktree harness/out/m72/).

Default proof, no flag env forcing ON: fresh build dir,
`env -u IDT3_RUST_CLIENT ./tools/build.sh` pass, CMake cache
IDT3_RUST_CLIENT:BOOL=ON, wasm 3,126,595 / JS 228,353
report-only (byte-size equal to M7.1g flag-on). A bare
emcmake configure with no -DIDT3_RUST_CLIENT also caches ON,
so the CMake option default alone selects the Rust client.
Linker map carries 8 idt3_rs_client_* entries and 9
idt3_c_client_* services, cl_rust.c.o linked. Explicit OFF
still builds: IDT3_RUST_CLIENT=OFF ./tools/build.sh pass,
cache OFF, wasm 2,853,794 / JS 228,353, no rs_client entry
symbols in the map, menu smoke pass. Default rebuilt after,
cache ON, same sizes. Artifact guardrails pass both times
(196 exported / 130 imported seams, 97 retired, 10 unlinked
within expiry, 445 host imports, size report only).

Default-build behavior: menu, map (aggressor 1200 frames),
timedemo (600), and bot-status smoke all pass. Corpus
--all: S1 demo, S2 ffa, S3 ffa-shouse, S4 ctf, S5
lifecycle, S6 netsched, S7 scenes pass; S8 synthvm fails
only the known virtual-clock stall subcheck (max delta
18ms < 130ms), threshold untouched, no golden moved.
Checks pass with --negative-test, no fault or volume drop:
remote-clients (17 legs, stub and faults caught; dedicated-
mode no-local-client, rcon, pure, download, reconnect,
redirect legs), connectionless (challenge/rcon/bans),
pure-clients, download-requests, status-table,
network-schedule, snapshot-codec (38494 do-nothing
differences, 179/179 bit flips caught), bot-match,
assembled-client --assets dist/baseoa (11 legs over
in-memory and native UDP loopback, deterministic rerun
identical, stub and 10 faults caught, demo ledger 10 demos
/ 11,748 snapshots / 0 errors), renderer-scenes (56 scenes,
negative faults noticed), qvm-traps (table 5 tests, ui
negative-test, cgame and game transcript checks on the
default dist). Plan legs map explicitly: remote/N-client =
remote-clients + assembled-client; dedicated-mode UDP =
remote-clients dedicated legs + assembled-client UDP
loopback legs + host-native UDP tests; browser transport
callback = idt3-host-web callback tests (8 pass, in cargo
test); pure/download/rcon/reconnect = pure-clients,
download-requests, connectionless, remote-clients and
assembled-client reconnect/pure legs. Local: cargo test
--locked 704 passed / 0 failed / 2 ignored, clippy
--workspace --all-targets -D warnings pass, fmt pass,
guardrails source pass (326 seams, 97 retired), sanity
full clean, git diff --check clean.

Screenshots harness/out/m72/shot-default-{menu,map,bots,
status,demo}.jpg 800x600, visually inspected: OpenArena
menu, aggressor corridor HUD, scoreboard Penguin 4 /
Angelyss 1 / UnnamedPlayer / Beret / Sarge, status console
map aggressor with five seat rows, demo frag frame. Pair
diff vs M7.1 shot-on (mean abs / fraction >16): menu
1.292/0.0016, bots 0.134/0.0008, status 0.288/0.0016; map
and demo shots are not frame-paired with the M7.1 route, so
their diffs (4.371/0.0869, 30.534/0.7379) measure frame
timing, not a visual regression claim either way.

CI disposition: branch CI failed on every push back through
M7.1 (e.g. e182f88 run 51822612077: wasm pass, loop-tests
and rust-guardrails fail; 9f6892b all three fail). Neither
failure was default-on-caused. (1) loop-tests
test_corpus_toml_sessions pinned corpus_version 2 against
the locked v3 corpus; pre-existing since the v3 bump, main
fixed the same pin in 9ca3fb3. Fixed in 02a3863 [gate]:
pin 3, exact version and session map still asserted, no
golden/session/volume change; before AssertionError 3 != 2,
after pass. (2) rust-guardrails
udp_client_host_challenge_connect_disconnect_scenario
panicked at the connect-packet assert deterministically in
CI while passing locally (30/30 stress) and on GCP. Test
defects, not product: connect before client_init
(client_init resets realtime and disconnects a not-running
core), one poll assumed to see challengeResponse, single
frame with no connect retransmit. Fixed in afe57a9: C init
order, bounded poll/frame loops, virtual-time frames so
CL_CheckForResend retransmits every 3000ms, stronger assert
(OOB marker plus connect verb, state/packet in message).
CI at afe57a9 (run 51825615646): wasm, loop-tests, and
rust-guardrails all success. The wasm job builds with
tools/build.sh defaults, so CI also proves default-on
build plus menu/map/timedemo/seeded-playback smoke.

Limitations carried, unchanged from M7.1 acceptance:
staged missing-pak download and browser-cache save/load
roundtrip not run end-to-end against a staged product
server; VoIP/Mumble 8.3; input bindings retained 8.1
adapter; endpoint table capped at 8192; settings refresh
can read some facts up to 30 frames old; mirror-prepend
actions can ride trap settles; localhost connect userinfo
can carry the pre-connect GUID until the following update;
legacy/current protocol 67/66 demo walk does not replicate
C's hang; S8 virtual-clock known, threshold untouched.

Next: independent M7.2 audit. No C deletion and no campaign
merge before Ryan's deletion verdict.

CI at evidence tip 3266d2b (run 51826722927): wasm,
loop-tests, and rust-guardrails all success. The commit
adding this line is docs-only.


## M7.2 default-on acceptance (2026-12-25)

Independent M7.2 audit at b1c7cc0 returned PASS WITH PUNCH
LIST with no deletion-blocking defect. Arbiter accepts M7.2:
Rust client is the product default (CMake option and
tools/build.sh ON at e182f88, Ryan flip verdict 2026-12-25),
explicit OFF still buildable, full B3 evidence on the
default build recorded above, CI green at b1c7cc0 (run
51827545642, all jobs success). Audit verified both CI
fixes tighten or faithfully restore rather than loosen:
corpus v3 pin (02a3863 [gate]) and UDP scenario C init
order with bounded poll/frame and stronger assert
(afe57a9, cl_main.c CL_Init/CL_CheckForResend shape).

Audit punch carried to the deletion verdict: staged
missing-pak download and browser-cache save/load roundtrip
still unrun end-to-end against a staged product server (the
main residual to weigh, since M7.3 removes the C fallback);
UDP test final Connected poll still single-shot (fails
loudly, cannot pass falsely); some evidence prose-only in
progress (closed independently by CI + auditor reruns);
README stale current-truth (M8.2 owns); C-renderer/profile
builds now pair with the Rust client via the CMake default.
Plus M7.1 limitations unchanged: VoIP/Mumble 8.3, bindings
8.1 adapter, endpoint cap 8192, refresh cadence,
mirror-prepend trap settles, localhost GUID userinfo
transient, protocol 67/66 demo-walk hang non-replication,
S8 virtual-clock known with threshold untouched.

Next: Ryan deletion verdict. No C product-path deletion and
no campaign merge before it.

## M7.3 start: merge origin/main, cbot interlace (2026-12-25)

Ryan deletion verdict 2026-12-25: named C client/transport
product paths leave the build, source stays as reference,
retained C remains, binder deletion is Phase 9. M7.3 starts
from 930048b. First step is merging origin/main bb379ab
(cbot PRs #12/#13/#15, merge-base fe350b2, campaign 164
ahead / main 20 ahead) into client-host-campaign.

Merge conflicts (10 files) and resolutions, preserving both
sides: binder/Cargo.lock and rust/Cargo.lock (HEAD lock plus
cargo metadata adding idt3-cbot only); binder/seams.toml
(client flip block then cbot block last, so feature seams
stay last per gen-rewrite-stats; 328 seams, 2 feature-gated,
97 retired); binder/src/console.rs (Engine holds both the
client host and the cfg(cbot) cbot host); binder/src/stats.rs
and engine/code/qcommon/rewrite_stats.h (client seams
189-195, cbot feature seams renumbered 196-197,
REWRITE_SEAM_COUNT 196 distribution / 198 cbot, regenerated
with tools/gen-rewrite-stats.py: 198 seams, 0 guards
inserted); docs/coverage.md (campaign scripted-input and
prediction rows kept, cbot intent row inserted, cbot
correction clause merged into prediction row);
engine/cmake/client.cmake (IDT3_RUST_CLIENT block and
IDT3_CBOT cl_cbot.c block both kept); rust/Cargo.toml
(workspace members union: cbot, client, host-native,
host-web); rust/runtime/src/lib.rs (client_host and
cfg(cbot) cbot_host modules and re-exports both kept).
Auto-merges checked: engine/CMakeLists.txt (IDT3_RUST_CLIENT
default ON and IDT3_CBOT default OFF both present),
tools/build.sh (Rust client default ON, IDT3_CBOT=1 opt-in
profiling only, binder cbot feature wired), binder/Cargo.toml
and rust/runtime/Cargo.toml (cbot feature off by default),
binder/src/lib.rs, basegame/missionpack cgame QVM cbot
definitions, guardrails crate graph, CI cbot runtime test.

Cbot interlace finding: cbot hooks CL_CreateCmd in
cl_input.c (a deletion-set file) through cl_cbot.c, which
reads C client state (cl/clc mirrors) and crosses
idt3_rs_cbot_decide / idt3_rs_cbot_load_map. In the Rust
client default that C create path is not the product path
(Rust make_usercmd is), so the hook must re-root onto the
Rust client host interface (ClientCore::inject_usercmd)
before cl_input.c leaves the build; IDT3_CBOT stays
default-off and distribution clients cannot turn cbot on.
That re-root is the next M7.3 commit, before deletion.

Merge evidence (local): guardrails source pass (328 seams,
97 retired); cargo test --locked 733 passed / 0 failed /
2 ignored; cargo test -p idt3-runtime --features cbot
92 passed / 0 failed / 1 ignored (summed test-result
lines); sanity --quick: all pass except cargo-fmt ordering
in rust/runtime/src/lib.rs, fixed with cargo fmt in rust/
(binder/ is not fmt-clean by design and was left alone).

Next: cbot re-root onto the Rust client host, then M7.3
deletion (build only, source retained).

Cbot re-root (interlace commit): the CL_CreateCmd branch in
cl_input.c is removed (stock human path restored in the
reference source). cl_rust.c CL_Frame, only under IDT3_CBOT,
calls CL_CbotIntent (facts from retained mirrors; mirror now
carries view_angles and parse_entities_num so facts are the
Rust client's, not stale C input state) and queues the intent
through command kind 28 into
ClientCore::queue_injected_usercmd. The next make_usercmd
consumes it once in place of keyboard/mouse/joystick
sampling, stamping serverTime, angle shorts, and weapon in
Rust, entering the same ring/packet path; clearing the queue
(instrument off) never injects. New client test
queued_cbot_intent_replaces_sampling_once. IDT3_CBOT remains
default-off; distribution builds compile none of the hook,
shim, or crossings. Evidence local: idt3-client and
idt3-runtime (cbot feature) tests pass; binder cargo check
--target wasm32-unknown-unknown passes with and without
--features cbot; guardrails source pass (328 seams).

## M7.3 deletion (2026-12-25)

Commits: cf57b46 (C client files leave the build, retained
adapter), a32645f (net_chan/net_ip/msg_rust leave the build,
server channels internalize), c0645a8 ([gate] snapshot-codec
and collision coverage re-rooted to check-local domain shims),
0964ac1 (binder deletions and retags), bab1801/3338c07
(extraction-defect and declaration fixes from CI).

Build removal, source retained as reference: cl_main.c,
cl_parse.c, cl_input.c, cl_net_chan.c, cl_cgame.c, cl_scrn.c,
cl_keys.c, net_chan.c, net_ip.c, msg_rust.c. IDT3_RUST_CLIENT
flag and OFF path removed (CMake option, client.cmake source
selection and *_C renames, tools/build.sh -D); the Rust client
is the only product client. IDT3_CBOT semantics unchanged:
default-off, distribution builds compile none of it.

Retained adapters, extracted verbatim with per-function
provenance, owners documented in each file header:
cl_retained.c (8.1 key bindings/chat/console fields, input
command registration and UI/cgame catcher event legs, screen
draw helpers, cgame trap service and VM lifecycle, retained
command handlers, CL_InitRetained cvar/command registration;
8.3 VoIP/Mumble; 8.4 video command handlers; Phase 9 mirror
globals, renderer init/shutdown, hunk/memory flush, harness
ledger) and net_retained.c (Phase 9 platform sockets/DNS,
loopback buffers, packet queue, OOB print, address
spelling/compare/LAN classification, multicast, Netchan_Init
cvars, plus MSG_Init and the empty MSG_ReportChangeVectors_f).
Nothing in either adapter parses server messages, generates
usercmds, owns connection state, sequences channels, or
routes packets. NET_OutOfBandData was not copied: its only
caller was reference cl_main.c. Dead wrappers with no
definition or retained caller (CL_VerifyCode,
CL_ShaderStateChanged, CL_ParseServerMessage, CL_WritePacket)
were deleted from cl_rust.c.

Server seat channels internalized into the binder over
netcode::channel (CEngine-owned state; datagrams still leave
through the retained platform send service). The four
idt3_c_sv_netchan_* services and the sv_netchans array are
gone; harness observer sequences mirror to a shim cache
(idt3_c_sv_netchan_observe) and the old-packet fault rewind
arrives through idt3_c_sv_netchan_rewind_pending, applied
before the next arrival is judged.

Binder crossings: 328 seams before (181 tagged 7.2 including
2 cbot feature seams; 97 retired), 300 after (2 feature-gated;
106 retired (nine of the ten C files; msg_rust.c has no retired entry because the all-C reference builds msg.c/huffman.c, already retired, never msg_rust.c)). Deleted or retired:
30 (msg codec and packet recode 15, channel 3, seven
unlinked cm plus cmd_sanitize, four server netchan services).
Retagged, reported separately from deletions: 152 (8.1: 9,
8.2: 1, 8.3: 3, 8.4: 2, Phase 9: 137). New crossings: the
two harness observer services above, Phase 9. All ten
unlinked seams in plan 3.2 retired; snapshot-codec and
collision coverage re-rooted to check-local shims over the
domain APIs in c0645a8, case volume and fault counts
unchanged, CM_* unlinked legs check-only under
IDT3_CM_CHECK_ONLY.

Deviations from plan 3.1 (40 delete / 9 retire / 130 retag
planned for the original 179; landed 29 delete-or-retire and
150 retag of the 179, plus cmd_sanitize and the 2 cbot
seams retagged Phase 9): 20 crossings could not be deleted
without moving composition that remains C-owned, and
deleting them would have been renaming. idt3_rs_md5_hex
retags 8.1: the GUID leg reads the qkey through retained
base-dir file semantics and sets cl_guid, both retained
surface. The eight idt3_rs_sv_host_* entries retag Phase 9:
Com_Frame frame order and packet routing in common.c
(pacing, event loop, console execute, SV_Frame, CL_Frame,
packet-queue flush, setjmp error boundary) did not move to
runtime in this slice, so sv_rust.c remains the shim until
Phase 9 as the plan already allowed for the file itself.
Eleven server services retag Phase 9: spell and classify
need platform DNS and local-interface facts, send packet is
the platform datagram send, and the eight FS services ride
files.c search-path/home/write semantics that binder VFS
state does not model. These are the punch list for Phase 9,
not silent scope cuts.

Evidence so far: merge CI run 51843244126 success; cbot
interlace CI run 51843970751 success; GCP distribution build
at 279e6ee wasm 3,127,431 bytes; GCP IDT3_CBOT=1 profiling
build wasm 3,183,966 bytes with cl_cbot in the map, and
harness/checks/cbot-match/check.py --negative-test PASS on
that profiling build (cbot-on 2394 cmds, 2250 moving, 678
attack; fault legs caught). Local: guardrails source pass
(300 seams, 106 retired); binder cargo check
--target wasm32-unknown-unknown pass with and without
--features cbot; rust cargo test --locked pass (0 failed);
git diff --check pass. Deletion evidence at 82f1416 (GCP checkout, distribution
build, wasm 2,903,859 / JS 228,064 report-only, down from
3,127,431 wasm at the cbot interlace tip): reference map and
artifact + source guardrails pass; linker map shows all ten
deleted objects at 0 in the product (cl_main reference 153,
cl_parse 11, cl_input 94, cl_net_chan 2, cl_cgame 17,
cl_scrn 22, cl_keys 48, net_chan 24, net_ip 51; msg_rust 0
in both, see retired note) with cl_rust 94, cl_retained 265,
net_retained 61 linked and no cl_cbot in the distribution
map. Menu, map, timedemo and bot-status smoke pass (shots
refreshed under harness/out/m73/). Corpus v3 --all: S1-S7
pass, S8 synthvm fails only the known virtual-clock subcheck,
threshold untouched, no golden moved. Named checks pass with
--negative-test and no fault or volume drop: remote-clients,
connectionless, pure-clients, download-requests,
status-table, network-schedule, snapshot-codec (re-rooted
shim), bot-match, assembled-client --assets dist/baseoa,
renderer-scenes, collision (re-rooted shim, after 5984db2
answered block checksum from the domain), and qvm-traps via
its check.json sweep commands (test_table plus ui/cgame/game
record, ui with --negative-test; there is no check.py there).
CI green on the pushed tip: run 51850003516 at 5984db2
(51846818872 at 82f1416 also success). Sanity --quick clean;
rust clippy --all-targets clean. Evidence log:
harness/out/m73/evidence.log on GCP, copied locally.

Next: M8 docs are not done in this slice. Remaining punch
list is the deviation set above (frame order/packet routing,
server-host entries, spell/classify/send/FS services, md5
GUID leg) for Phase 9, plus the retained adapters for
8.1/8.3/8.4. No PR opened and no merge to main in M7.3.

## M7.3 deletion acceptance (2026-12-25)

Independent M7.3 audit returned PASS WITH PUNCH LIST, no
must-fix. Arbiter accepts M7.3: the Rust client is the only
product client, the ten named C client/transport files are out
of the build with source retained as reference, retained C
remains in cl_retained.c/net_retained.c under 8.1/8.3/8.4/
Phase 9 owners, and binder deletion stays Phase 9. The
20-crossing deviation from plan 3.1 (crossings retagged
Phase 9/8.1 instead of deleting: eight idt3_rs_sv_host_*
entries, eleven server services, the md5 GUID leg) is judged
justified: deleting them without moving Com_Frame frame order,
packet routing, platform DNS/send, and files.c search-path
semantics would have been renaming, not an ownership move.
They are Phase 9/8.1 punch, recorded in the M7.3 entry above
and in docs/architecture.md.

Audit punch list, cheap items fixed in M8 (fba0e82): md5_hex
seam caller corrected from reference cl_main.c to the retained
cl_retained.c/cl_rust.c legs with 8.1 owner clarified;
net_retained wording corrected (NET_Event/NET_SendPacket are
Phase 9 platform dispatch and routing of composed datagrams,
not "nothing routes packets"; the M7.3 entry's sentence to
that effect is superseded by this note); dead
CL_SetCGameTime/CL_AdjustTimeDelta deleted from cl_retained.c
(no product caller: only reference cl_main.c and each other;
linker-map proof in the M8.1 entry), CL_FirstSnapshot kept
with owner named (Phase 9 mirror leg carrying 8.3 VoIP/Mumble
init, called by the cl_rust.c shim); provenance wording in
both retained adapters now matches renamed/adapted extraction
instead of claiming verbatim; binder command kind 28
(cbot inject) cfg-gated under the cbot feature, so
distribution binder builds compile none of it (the
ClientCore::queue_injected_usercmd domain API stays, tested
in rust/client); stale IDT3_RUST_CLIENT comments removed
(binder/src/client_host.rs, cl_rust.h).

Punch carried past M8, unchanged: staged missing-pak download
and browser-cache save/load roundtrip unrun end-to-end against
a staged product server; VoIP/Mumble 8.3; input bindings
retained 8.1 adapter; endpoint table capped at 8192; settings
refresh can read some facts up to 30 frames old; localhost
connect userinfo can carry the pre-connect GUID until the
following update; legacy/current protocol 67/66 demo walk does
not replicate C's hang; S8 virtual-clock known, threshold
untouched; the 20-crossing Phase 9/8.1 residue above; cbot
intent queued once per frame from CL_Frame (profiling only,
default-off).

## M8.1 full verification, M8.2 docs (2026-12-25)

Verification at fba0e82 (punch tip) plus the [gate] fix
below; docs at 31e2d3e. Exact commands and outcomes; known
failure is only S8 virtual-clock, threshold untouched, no
golden moved. Evidence log: harness/out/m8/evidence-gcp.log
(GCP checkout ~/idtech3-client-host-check, distribution build
wasm 2,903,331 / JS 228,064 report-only).

Local:
- (cd rust && cargo test --locked): 734 passed, 0 failed,
  2 ignored. cargo test --locked -p idt3-runtime
  --features cbot: 92 passed, 0 failed, 1 ignored.
- (cd rust && cargo fmt --check): clean. cargo clippy
  --locked --all-targets (and -- -D warnings): 0 warnings.
- python3 tools/check-rust-guardrails.py source: pass
  (300 seams, 2 feature-gated, 106 retired).
- (cd binder && cargo check --locked --target
  wasm32-unknown-unknown), with and without --features cbot:
  pass both (kind 28 gate compiles both ways).
- python3 -m unittest discover tools/tests: 128 tests OK,
  6 skipped.
- ./tools/sanity.py --baseline 25533c4: clean, all ten
  checks pass.
- python3 harness/checks/client-guid/check.py
  --negative-test: PASS (1500 digests, 0 differences; stub
  and 5/5 faults caught). Changed-root negative tests: the
  M8 diff touches binder/C retained/seams, no check root
  crate; cbot-match and client-guid are the changed-path
  checks and both ran --negative-test.

GCP (pack/UDP legs, each rc recorded in the evidence log):
- ./tools/build.sh: rc 0. tools/build-reference-map.sh:
  rc 0. Guardrails source and artifact: rc 0 both.
  Linker maps: ten deleted objects 0 in product
  (net_ip substring hits are the net_ip/net_ip6 cvar globals
  in net_retained.o), present in reference (cl_main 153,
  cl_parse 11, cl_input 94, cl_net_chan 2, cl_cgame 17,
  cl_scrn 22, cl_keys 48, net_chan 24, net_ip 53, msg_rust
  0 in both); cl_rust 94, cl_retained 265, net_retained 61
  linked; no cl_cbot in distribution map.
  CL_SetCGameTime/CL_AdjustTimeDelta 0 in product, 2 in
  reference; CL_FirstSnapshot 2 in both.
- Smoke menu, --map aggressor --wait-frames 1200,
  --timedemo --wait-frames 600, --seeded-playback
  --seed 1337 --samples 20: rc 0 each.
- ./tools/corpus.py run --all: S1 demo, S2 ffa,
  S3 ffa-shouse, S4 ctf, S5 lifecycle, S6 netsched,
  S7 scenes pass; S8 synthvm FAIL only the known
  virtual-clock subcheck (max delta 18ms < 130ms). rc 1
  for that leg alone.
- Named checks, each --negative-test, rc 0:
  renderer-scenes, network-schedule, connectionless,
  pure-clients, download-requests, collision,
  snapshot-codec, remote-clients (N-client/dedicated-mode),
  bot-match, assembled-client --assets dist/baseoa
  (remote/N-client plus assembled client, in-memory and
  UDP), qvm-traps sweep commands (test_table, ui/cgame/game
  record --repeat 2, ui --negative-test).
- qvm-runtime --negative-test initially rc 1: check host
  failed to link, undefined Com_RaisePendingError (M7.1b
  added the call to vm_rust.c; the check host had no
  definition). Defect, not prose: fixed in 9a3e36b [gate]
  with pending-error stubs copied from common.c semantics
  (first pending wins, raise clears then Com_Errors); no
  case/fault/golden change. Rerun on GCP at 9a3e36b:
  QVM RUNTIME CHECK PASS, rc 0, stub and wrong-trap-arg
  negative tests caught.
- Cbot profiling: IDT3_CBOT=1 ./tools/build.sh rc 0
  (wasm 2,960,400), cbot-match --negative-test rc 0,
  CBOT MATCH CHECK PASS with fault legs caught.

CI: run 51852716855 success at fba0e82, 51854214933 success
at 31e2d3e; final-tip run recorded in the PR.

M8.2 docs truth-up (31e2d3e): README (Rust client only
product client, C source retained reference not built,
retained owners, seams 300/106, build/run, Next phases),
architecture (landed disposition, 20-crossing residue,
retained adapters), coverage (connection/session, client
downloads, server browser rows naming remote-clients,
assembled-client, connectionless, download-requests;
protocol 67/66 divergence on the demo row), campaign-state,
AGENTS binder paragraph. Canonical screenshots:
docs/images/rust-client-menu.jpg and rust-client-map.jpg
(post-deletion menu/map). Full sets stay harness/out/m71,
m72, m73 for the PR; only the canonical pair is in the repo.

M8.3 final audit and hand-off (2026-12-25): hand-off audit
initially FAILed on hand-off grounds only (PR conflicting
after main moved, screenshots not embedded, doc staleness);
repaired by merging main 4b10191 (botlib M2, PC parser,
record v2; 5 union conflicts, all preserved), embedding 19
screenshots in PR #23 via commit-then-prune raw URLs
(verified 200, canonical pair only in repo), and fixing the
stale docs. Seams after the botlib interlace: 311 (2 cbot
+ 11 rust-pc feature-gated), 106 retired. Evidence on the
merged tip bc566ea: cargo 831 passed, 0 failed, 4 ignored;
clippy/fmt clean; guardrails source and artifact pass;
sanity clean; tools tests 134 OK; GCP distribution build
wasm 2,903,764 bytes, JS 228,064 bytes, report-only;
linker maps prove the ten deleted objects absent in the
product and present in the reference; smoke menu, map,
timedemo, bot-status, and seeded playback pass; corpus
S1-S7 pass with S8 failing only the known virtual-clock
subcheck; named negative checks all pass (remote-clients,
connectionless, pure-clients, download-requests,
status-table, network-schedule, snapshot-codec, collision,
bot-match, assembled-client, renderer-scenes, qvm-traps,
qvm-runtime, client-guid, cbot-match, rust-pc build and
smoke). CI runs 51858939802 and 51858937039 success.
Ryan merged PR #23 on 2026-12-25 (merge 7aa2199). The 7.2
client host and network channel campaign is complete.
Punch carried is the list in the M7.3 acceptance entry
above.
