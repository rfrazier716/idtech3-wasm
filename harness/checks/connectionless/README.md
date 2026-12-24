# Connectionless check (provisional)

What the server does with a datagram that is not for an established game
channel, and which seat game traffic belongs to: `SV_PacketEvent`,
`SV_ConnectionlessPacket`, `SVC_Status`, `SVC_Info`, `SVC_RemoteCommand`,
`SV_GetChallenge`, `SV_AuthorizeIpPacket` and `SV_DirectConnect` up to
`newcl = &temp`, with the flood book, the outbound bucket, the challenge
book and the ban test. The Rust side is `server::Lobby`
(`rust/server/src/lobby.rs`).

    .venv/bin/python harness/checks/connectionless/check.py --negative-test

- `driver.c`: the **reference arms** of `sv_main.c` and `sv_client.c`
  (`IDT3_C_FLOOD`, `IDT3_C_BROWSER`, `IDT3_C_RCON`, `IDT3_C_ROUTE`,
  `IDT3_C_CHALLENGES`, `IDT3_C_BANS`), extracted by `check.py` by their
  markers into `region.c`, plus `SV_DropClient`'s challenge forget and
  `NET_CompareBaseAdrMask`/`NET_CompareBaseAdr`/`NET_CompareAdr` from
  `net_ip.c`. It links the engine's own `msg.c`, `huffman.c`, `cmd.c` and
  `q_shared.c`, and stubs the rest (console, cvars, the network send, the
  resolver, `Cmd_ExecuteString`). Built with and without `STANDALONE`.
- `drive.rs`: the **Rust arm**, a generated Cargo package over
  `rust/server` (never the binder). It is the host: it fills `Facts`,
  passes the scripted `rand()` as `draw`, and performs every `Act` as the
  product's C does from M2.3 on, including the `Act::Authorize` recipe
  (resolve, ask, or fall back through `Lobby::authorize_unreached`).
- `stub.c`: a lobby that does nothing (the negative test).

Both read the same stream files and print, per datagram, every console
line (with the developer flag), every packet sent, the seat game traffic
went to, the connect that goes on, the rcon command run and the number
of `rand()` draws. The lines have to be equal. `--negative-test` also runs
`stub.c` and each fault of `drive.rs` (`drive --faults`), and all of them
must be caught. The check also fails when a kind of outcome (`OUTCOMES`
in `check.py`) never occurs.

## Stream format (one text file per stream)

A stream is read top to bottom. `#` starts a comment; blank lines are
ignored. Byte strings are lowercase hex (`-` for empty). A **peer** is one
token `KIND:ADDR:PORT:SCOPE`: `KIND` is the `netadrtype_t` number (1 bot,
2 loopback, 3 broadcast, 4 IPv4, 5 IPv6, 6 multicast6), `ADDR` is the hex
address (8 digits for IPv4, 32 for IPv6, `-` for the rest), `PORT` and
`SCOPE` are integers, the port as the network layer keeps it. `none` is
`NA_BAD` (no address).

The first line is `build authorize` (the product's build) or `build
standalone` (`STANDALONE`: no `ipAuthorize`, no authorize server, no
`LEGACY_PROTOCOL`).

A `setting` line starts a block that resets everything to its default
(below); the lines after it, up to the first other line, belong to it:

| Line | Meaning (default) |
|---|---|
| `maxclients N` | `sv_maxclients` (8); every seat starts free |
| `protocol N` / `legacy N` | `com_protocol` (71) / `com_legacyprotocol` (0) |
| `single 0\|1` | `g_gametype` is single player (0) |
| `rcon HEX` / `serverinfo HEX` | `sv_rconPassword` / `Cvar_InfoString(CVAR_SERVERINFO)` |
| `minping F` / `maxping F` | `sv_minPing` / `sv_maxPing` (0) |
| `recon N` | `sv_reconnectlimit` (0) |
| `gamename HEX` | `com_gamename` |
| `hostname HEX` / `mapname HEX` / `voice HEX` / `game HEX` | `sv_hostname`, `sv_mapname`, `sv_voipProtocol`, `fs_game` |
| `private N` / `gametype N` / `pure N` / `needpass N` | `sv_privateClients`, `sv_gametype`, `sv_pure`, `g_needpass` |
| `standalone 0\|1` | `com_standalone` |
| `authserver PEER` | `svs.authorizeAddress` (`none`) |
| `resolve PEER` | what resolving `AUTHORIZE_SERVER_NAME` gives (`none`: it fails) |
| `strict HEX` | `sv_strictAuth` |
| `seat I STATE PEER QPORT LAST SCORE PING NAME` | seat `I`: `cl->state` (0 free … 4 active), address, qport, `lastConnectTime`, score, ping, name |
| `ban PEER SUBNET EXCEPTION` | a `serverBans` entry |

Events:

| Line | Event |
|---|---|
| `rand N N ...` | the values the scripted `rand()` returns from here; after them, `(n * 7919 + 13) & 0x7fff` for the stream's n-th draw |
| `packet ms=N time=N from=PEER lan=0\|1 text=HEX bytes=HEX` | a datagram: `Sys_Milliseconds()`, `svs.time`, the sender, `Sys_IsLANAddress`, `NET_AdrToString(from)`, the bytes received |
| `forget PEER` | `SV_DropClient`'s challenge forget for a client at `PEER` |
| `clear` | `SV_Shutdown` (the challenge book only) |

`check.py` writes a squeezed connect as `squeeze=HEX` (the text) and turns
it into `bytes=` with `driver squeeze` (`NET_OutOfBandData`'s
`Huff_Compress(msg, 12)`) before either arm reads the stream: the stock
server decodes every datagram whose bytes 4–10 read `connect`.

## Output (what both arms print)

```
packet N
console dev|note TEXT      Com_DPrintf / Com_Printf, one line per call
send PEER TEXT             NET_OutOfBandPrint, in order
game SEAT                  game traffic for this seat (SV_Netchan_Process)
connect qport=N challenge=N compat=0|1 userinfo=TEXT
exec TEXT                  Cmd_ExecuteString under the rcon redirect
draws N
```

Text is escaped the same way on both sides: `\\`, `\n`, and `\xHH` for any
byte outside 0x20..0x7e. Console lines come first, then the other effects.
C sends before its `Com_DPrintf` on the protocol and ping refusals, while
the lobby prints and then acts; console and network are separate channels,
so that order is not compared (M2.1b audit). A translated port is compared
through the later packets that route by it.

## Coverage

The generated streams: five explicit ones for the M2.1b audit's Q1–Q6
(the authorize decision for LAN, IPv6 and standalone askers, the 5000 ms
boundary and the resolver; `ipAuthorize` accept with the browser protocol
68 and the connect after it; the quick reject's qport-only and port-only
matches, its `break`, free and in-use bot seats; `compat` without a
protocol key; a LAN connect under `minping`, the userinfo length boundary,
a negative client challenge), and six random ones (four `build authorize`,
two `build standalone`) with every question in several cases, every
address kind, bursts from one address and from many, browser replies with
refused keys, rcon right/wrong/unset/flooded, bans and exceptions at
connect, the challenge lifecycle with known draws, raw and squeezed
connects, `forget`, `clear`, and game traffic with translated ports and
cut packets.

Not compared, on purpose:

- **No-network senders and the challenge book.** C's challenge scans call
  `NET_CompareAdr` per stored entry, which prints `NET_CompareBaseAdr: bad
  address type` for each entry of the sender's own no-network kind; the
  Rust book (`challenges.rs`, since before M2) never matches such entries
  and prints nothing. Sockets deliver only IPv4, IPv6 and loopback, so a
  bot or broadcast address never asks for a challenge; the streams send
  no `getchallenge` from those kinds (they still send everything else).
- **An `NA_BAD` sender of `ipAuthorize` while the authorize address is
  unresolved** (M2.1b audit nit): C complains, Rust is silent. Unreachable
  for the same reason; the streams have no `NA_BAD` senders.
- `SV_DirectConnect` past `newcl = &temp` (seat choice, M3.2) and the rcon
  command itself (`Cmd_ExecuteString` is stubbed: it prints `ran <cmd>`,
  which the redirect sends back).

## Re-rooting pattern (for M2.4 / M3.5 / M3.9)

A provisional check that today builds the **product arm** of `sv_*.c` and
links `libidt3_binder.a` breaks when its seams are deleted. Re-root it
like this check:

1. **Reference arm, extracted.** `check.py` extracts the `IDT3_C_*`
   reference regions from the engine sources by their marker lines
   (`between`/`function` in `check.py`) and builds them with the real
   headers (`-I engine/code`), the engine's own pure helpers (`msg.c`,
   `huffman.c`, `cmd.c`, `q_shared.c`) and a `driver.c` that stubs the
   rest and prints effects. Never copy C bodies into the driver;
   extraction fails loudly when the source moves.
2. **Rust arm, crates-native.** A generated Cargo package under `--out`
   (`build_rust`: `[workspace]`, path dependencies on `rust/<crate>`, the
   engine's `Cargo.lock` copied, built from `rust/` so the pinned
   toolchain applies). The program is the host: it builds the crate's
   facts from the stream and performs what the crate answers. It never
   links the binder.
3. **One input, two printers.** Streams are generated once (Python, seeded)
   and read by both arms; anything only one side can compute (here, the
   Huffman encoding) is computed once, by the reference, before either arm
   reads the stream.
4. **Negative test.** A `stub.c` that does nothing, and faults in the Rust
   host (`--faults`), each spoiling one input or act; plus an `OUTCOMES`
   list so that a generator that stopped reaching a branch fails.
5. **Selection.** `check.json`: `crates` rooted at the owning crate,
   `expires` about 30 days out.

Retire into the corpus (several clients behind one address, an authorize
server, browser queries) by the `expires` date in `check.json`.
