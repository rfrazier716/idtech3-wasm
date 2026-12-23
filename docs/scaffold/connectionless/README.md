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
- `check.py`: the steps. `generate_streams` is filled (see below); the
  rest is `NotImplementedError`.

## Stream format (M2.2, one text file per stream)

A stream is read top to bottom. `#` starts a comment; blank lines are
ignored. Byte strings are lowercase hex (`HEX`, `""` for empty). Integers
are decimal. A **peer** is one token `KIND:ADDR:PORT:SCOPE`, where `KIND`
is the `Peer::kind` number (0 bad, 1 bot, 2 loopback, 3 broadcast, 4 IPv4,
5 IPv6, 6 multicast6, 7 unspec), `ADDR` is hex of the address bytes (8 hex
digits for IPv4, 32 for IPv6, `-` for every other kind), `PORT` and
`SCOPE` are integers. `none` stands for an absent authorize server.

Settings (a `setting` line starts a block; a block is emitted as one
`Event::Set`; keys not written keep their defaults: zero, empty, off):

| Line | Meaning |
|---|---|
| `setting` | starts a new settings block; the lines below belong to it |
| `protocol N` | `com_protocol->integer` (`Facts::protocol`) |
| `legacy N` | `com_legacyprotocol` (`Facts::legacy_protocol`) |
| `single 0\|1` | `Facts::single_player` |
| `rcon HEX` | `sv_rconPassword` |
| `serverinfo HEX` | `Cvar_InfoString(CVAR_SERVERINFO)` |
| `minping F` / `maxping F` | `sv_minPing` / `sv_maxPing` (challenge admission) |
| `recon N` | `sv_reconnectlimit` |
| `gamename HEX` | browser game name (`browser.gamename`); also the `getchallenge` game test |
| `bprotocol N` | browser protocol (`browser.protocol`, = `legacy` when that is above zero) |
| `hostname HEX` / `mapname HEX` / `voice HEX` / `game HEX` | browser fields |
| `private N` / `gametype N` / `pure N` / `needpass N` | browser integers |
| `bminping N` / `bmaxping N` | browser ping limits (`browser.min_ping`/`max_ping`) |
| `seat I IN_USE PEER QPORT LAST PRESENT BOT SCORE PING NAME` | seat `I` (in order): `IN_USE` 0/1, `LAST` = `lastConnectTime`, `PRESENT`/`BOT` 0/1, `NAME` hex |
| `authorize off` | no authorize (STANDALONE build: `Facts::authorize` is `None`) |
| `authorize on STANDALONE SERVER GAME STRICT` | `Authorize`: `STANDALONE` 0/1, `SERVER` a peer or `none`, `GAME` and `STRICT` hex |
| `ban FAMILY ADDR32 SUBNET EXCEPTION` | a ban; `FAMILY` 0 other, 1 loopback, 2 IPv4, 3 IPv6; `ADDR32` 32 hex digits; `EXCEPTION` 0/1 |

Events (after the settings they follow; `rand` and `clear` are the same
for both arms):

| Line | Event |
|---|---|
| `rand N N ...` | `Event::Rand`: the scripted `rand()` values from here, shared with driver.c |
| `packet ms=N time=N from=PEER lan=0\|1 text=HEX bytes=HEX` | `Event::Packet`: `ms` is `Sys_Milliseconds()` read once, `time` is `svs.time`, `text` is `NET_AdrToString(from)`, `bytes` is the datagram as received (including the `ff ff ff ff` marker, if any) |
| `unreached TIME` | `Event::Unreached`: the authorize fallback at `server_time` |
| `forget PEER` | `Event::Forget`: `SV_DropClient` |
| `clear` | `Event::Clear`: `SV_Shutdown` |

Settings lines and `rand` lines may appear between events; a `setting`
line closes the previous block.

## Output (what both arms print, line for line)

Per datagram: one line per console line, then one line for the act, then
`draws N`. Text is escaped the same way on both sides: `\\` for a
backslash, `\n` for a newline, `\xHH` for any byte outside 0x20..0x7e.

```
console dev|note TEXT      Line::developer / Line::note, TEXT escaped
act drop
act game seat=I port=P|-
act reply to=PEER oob=TEXT        one line per OOB payload, in order
act connect qport=N challenge=N compat=0|1 userinfo=TEXT
act rcon TEXT
act authorize entry=N number=N theirs=N timed_out=0|1 ask=TEXT response=TEXT
draws N
```

Draws are the calls to the scripted `rand()` the datagram made. The
driver prints lines, not the order in which C performed them: console
lines and OOB sends are separate channels (M2.1b audit, line order).

## Coverage (the M2.1b audit's Q1–Q6, explicitly)

`generate_streams` writes these cases on top of the broad random streams.
Each one is a case the differential check must fail under the matching
mutant (audit `dd184f8`, "Next"):

- **Q1 authorize decision:** `getchallenge` from a LAN IPv4, an IPv6, and
  a standalone asker (no `Act::Authorize`), and from a non-LAN IPv4 (one);
  `timed_out` at exactly 5000 ms (false) and 5001 ms (true).
- **Q2 accept protocol:** `legacy 68`, `protocol 71`, then `ipAuthorize`
  accept: the reply names 71.
- **Q3 accept keeps the entry:** a connect after the accept is admitted.
- **Q4 quick reject:** qport-only and port-only matches with two matching
  seats (the first decides and breaks), and a free bot seat that draws no
  complaint.
- **Q5 compat:** `legacy 0`, connect without a `protocol` key is refused
  with the reply naming 71.
- **Q6 edges:** a LAN connect under `minping` is admitted; userinfo at the
  length boundary (`ip + userinfo + 4` at 1023 and 1024); `theirs` negative.

Connect datagrams carry a realistic userinfo (100 bytes or more). The
raw (uncompressed) `connect "..."` form is generated here; the squeezed
form belongs to `packet-routing`.

## Re-rooting pattern (for M2.4 / M3.5 / M3.9)

Written here, as M2.2 requires; the gate commit copies it into the check's
README. A re-root replaces the reference arm's *product* call with a
generated Cargo package path-depending on `rust/` crates (the
`material-parse` pattern). The check builds the reference arm from the
same source, extracted by its `IDT3_C_*` marker, and never links the
binder for its Rust arm. Streams and expected output are generated
once, and both arms read the same file.
