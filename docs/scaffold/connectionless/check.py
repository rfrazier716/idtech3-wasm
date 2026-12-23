#!/usr/bin/env python3
"""M2.2 scaffold: connectionless check, server::Lobby against the reference
arms of SV_ConnectionlessPacket and its handlers (sv_main.c, sv_client.c).

Both arms read the same generated datagram streams and print reply bytes,
console text with the developer flag, the act taken, seat/port fix-ups and
the draws per datagram; the lines have to be equal. --negative-test also
shows that a Lobby that does nothing is caught, and each fault in drive.rs
(and faults.c, if any).

Moves to harness/checks/connectionless/ in M2.2's [gate] commit, with
check.json (crates ["idt3-server"], expires 2027-01-22). The stream format
is in README.md. Only generate_streams is filled here; the rest waits for
the drive.rs signature defect (escalation D1 in the progress doc).
"""
import argparse
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent

OOB = b"\xff\xff\xff\xff"
FROM_TEXT = {"v4": "10.0.0.1:27960"}
KIND_LOOPBACK, KIND_BOT, KIND_IP, KIND_IP6 = 2, 1, 4, 5
GAME = "baseoa"
LIMIT = 1024  # info::LIMIT (MAX_INFO_STRING)


# --- peers and datagrams -------------------------------------------------

def peer(kind: int, addr: str = "-", port: int = 27960, scope: int = 0) -> str:
    """A peer token, KIND:ADDR:PORT:SCOPE (README)."""
    return f"{kind}:{addr}:{port}:{scope}"


def v4(a: int, b: int, c: int, d: int, port: int = 27960) -> str:
    return peer(KIND_IP, f"{a:02x}{b:02x}{c:02x}{d:02x}", port)


def v4_text(a: int, b: int, c: int, d: int, port: int = 27960) -> str:
    return f"{a}.{b}.{c}.{d}:{port}"


def v6(hex32: str, port: int = 27960) -> str:
    return peer(KIND_IP6, hex32, port)


def hexs(text) -> str:
    data = text.encode() if isinstance(text, str) else bytes(text)
    return data.hex()


def oob(text: str) -> bytes:
    return OOB + text.encode()


def issue_number(first: int, second: int, now: int) -> int:
    """The challenge number getchallenge gives (E1): fresh = (r1 << 16) ^ r2,
    number = fresh ^ server time, as 32-bit ints."""
    fresh = ((first << 16) ^ second) & 0xFFFFFFFF
    return ((fresh ^ now) + 2**31) % 2**32 - 2**31


def connect_line(userinfo: str) -> str:
    return f'connect "{userinfo}"\n'


def userinfo(challenge: int, qport: int, protocol: int | None = 71,
             pad: int = 0, name: str = "player") -> str:
    """A realistic connect userinfo of at least 100 bytes (README)."""
    parts = []
    if protocol is not None:
        parts.append(f"\\protocol\\{protocol}")
    parts.append(f"\\challenge\\{challenge}\\qport\\{qport}\\name\\{name}"
                 f"\\rate\\25000\\snaps\\20\\model\\sarge/default")
    text = "".join(parts)
    if pad:
        text += "\\pad\\" + "x" * max(0, pad - len("\\pad\\"))
    return text


class Stream:
    """Builds one stream file's lines (README format)."""

    def __init__(self):
        self.lines: list[str] = []

    def line(self, text: str):
        self.lines.append(text)

    def setting(self, *, protocol=71, legacy=0, single=0, rcon="secret",
                serverinfo="", minping=0.0, maxping=0.0, recon=0,
                gamename=GAME, bprotocol=None, bminping=0, bmaxping=0):
        self.line("setting")
        self.line(f"protocol {protocol}")
        self.line(f"legacy {legacy}")
        self.line(f"single {single}")
        self.line(f"rcon {hexs(rcon)}")
        self.line(f"serverinfo {hexs(serverinfo)}")
        self.line(f"minping {minping}")
        self.line(f"maxping {maxping}")
        self.line(f"recon {recon}")
        self.line(f"gamename {hexs(gamename)}")
        self.line(f"bprotocol {bprotocol if bprotocol is not None else (legacy or protocol)}")
        self.line(f"hostname {hexs('idt3 test')}")
        self.line(f"mapname {hexs('oa_ctf2')}")
        self.line(f"bminping {bminping}")
        self.line(f"bmaxping {bmaxping}")

    def seat(self, index, in_use, peer_token, qport, last, present=0, bot=0,
             score=0, ping=0, name="p"):
        self.line(f"seat {index} {int(in_use)} {peer_token} {qport} {last} "
                  f"{present} {bot} {score} {ping} {hexs(name)}")

    def authorize(self, server: str | None, standalone=0):
        if server is None:
            self.line("authorize off")
        else:
            self.line(f"authorize on {standalone} {server or 'none'} "
                      f"{hexs(GAME)} {hexs('')}")

    def rand(self, values):
        self.line("rand " + " ".join(str(v) for v in values))

    def packet(self, ms, time, from_peer, from_text, data: bytes, lan=0):
        self.line(f"packet ms={ms} time={time} from={from_peer} lan={lan} "
                  f"text={hexs(from_text)} bytes={data.hex()}")

    def text(self) -> str:
        return "\n".join(self.lines) + "\n"


# --- the streams ---------------------------------------------------------

def q1_authorize(streams: list[Stream]):
    """Q1: the authorize decision, and timed_out at the boundary."""
    s = Stream()
    s.setting(protocol=71)
    s.authorize(v4(10, 0, 0, 9), standalone=0)
    s.rand([1, 2, 3, 4, 5, 6])
    # Non-LAN IPv4: asked of the authorize server.
    s.packet(1000, 1000, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1),
             oob("getchallenge 111 " + GAME))
    # LAN IPv4: answered now (no ask).
    s.packet(1200, 1000, v4(10, 0, 0, 2), v4_text(10, 0, 0, 2),
             oob("getchallenge 222 " + GAME), lan=1)
    # IPv6: never asked.
    s.packet(1400, 1000, v6("20010000000000000000000000000001"),
             "[2001::1]:27960", oob("getchallenge 333 " + GAME))
    # Standalone asker: setting-level standalone (the same asker, after a flip).
    s.setting(protocol=71)
    s.authorize(v4(10, 0, 0, 9), standalone=1)
    s.packet(1600, 1000, v4(10, 0, 0, 3), v4_text(10, 0, 0, 3),
             oob("getchallenge 444 " + GAME))
    # timed_out boundary: first wait starts at 1000 (see issue's waiting_since).
    s.setting(protocol=71)
    s.authorize(v4(10, 0, 0, 9), standalone=0)
    s.packet(2000, 1000, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4),
             oob("getchallenge 555 " + GAME))
    s.packet(3000, 6000, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4),
             oob("getchallenge 556 " + GAME))  # waited exactly 5000: not timed out
    s.packet(4000, 6001, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4),
             oob("getchallenge 557 " + GAME))  # waited 5001: timed out
    streams.append(("q1-authorize", s))


def q2_q3_accept(streams: list[Stream]):
    """Q2: accept replies with com_protocol (71), not the browser's 68.
    Q3: an accept keeps the entry, so the connect after it is admitted."""
    s = Stream()
    s.setting(protocol=71, legacy=68, bprotocol=68)
    s.authorize(v4(10, 0, 0, 9))
    s.rand([7, 9, 11, 13])
    number = issue_number(7, 9, 1000)
    s.packet(1000, 1000, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1),
             oob("getchallenge 42 " + GAME))
    # The authorize server accepts the number the ask carried.
    s.packet(1500, 1100, v4(10, 0, 0, 9), "10.0.0.9:27960",
             oob(f"ipAuthorize {number} accept"))
    s.packet(2000, 1200, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1),
             oob(connect_line(userinfo(number, 1234))))
    streams.append(("q2-q3-accept-protocol", s))


def q4_quick_reject(streams: list[Stream]):
    """Q4: the quick reject. Seat 0 matches by port and is not recently
    connected, seat 1 matches by qport (port 27962) or port and is recent, so
    the first match decides and breaks (1), a qport-only match (2), a
    port-only match (3). A free bot seat draws no complaint (4)."""
    s = Stream()
    s.setting(protocol=71, recon=30)
    s.authorize(None)
    s.rand([0] * 8)
    t = 100000
    s.seat(0, True, v4(10, 0, 0, 5), 1, 0)            # X:27960 qport 1, long ago
    s.seat(1, True, v4(10, 0, 0, 5), 5, t - 100)      # X:27962 qport 5, just connected (see below)
    s.seat(2, False, peer(KIND_BOT), 0, 0)            # free bot seat
    s.packet(t, t, v4(10, 0, 0, 5), "10.0.0.5:27960",
             oob(connect_line(userinfo(0, 5))))       # 1: seat 0 by port, not recent: break, go on
    s.packet(t + 1, t + 1, v4(10, 0, 0, 5), "10.0.0.5:27964",
             oob(connect_line(userinfo(0, 5))))       # 2: seat 1 by qport only, recent: reject
    s.packet(t + 2, t + 2, v4(10, 0, 0, 5), "10.0.0.5:27962",
             oob(connect_line(userinfo(0, 9))))       # 3: seat 1 by port only, recent: reject
    s.packet(t + 3, t + 3, peer(KIND_BOT), "bot",
             oob(connect_line(userinfo(0, 2))))       # 4: bot sender, free bot seat: no complaint
    streams.append(("q4-quick-reject", s))


def q5_compat(streams: list[Stream]):
    """Q5: legacy 0, a connect without a protocol key is refused, not compat."""
    s = Stream()
    s.setting(protocol=71, legacy=0)
    s.authorize(None)
    s.rand([0] * 4)
    s.packet(1000, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7),
             oob(connect_line(userinfo(0, 3, protocol=None))))
    s.packet(1100, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7),
             oob(connect_line(userinfo(0, 3, protocol=71))))
    streams.append(("q5-compat", s))


def q6_edges(streams: list[Stream]):
    """Q6: a LAN connect under minping is admitted (the ping limits skip LAN);
    the userinfo length boundary (ip + userinfo + 4 at 1023 fits, 1024 is
    refused); a negative theirs."""
    s = Stream()
    s.setting(protocol=71, minping=1000, maxping=0)
    s.authorize(None)
    s.rand([0, 0, 0, 1])
    lan_number = issue_number(0, 0, 1000)
    s.packet(1000, 1000, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8),
             oob("getchallenge 5 " + GAME), lan=1)
    s.packet(1100, 1100, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8),
             oob("getchallenge -9 " + GAME))           # theirs negative, non-LAN
    s.packet(1200, 1200, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8),
             oob(connect_line(userinfo(lan_number, 4))), lan=1)
    # Userinfo length boundary. ip is "10.0.0.6:27960" (14 bytes); the
    # userinfo is cut to 1023; ip + userinfo + 4 >= 1024 is refused.
    ip_len = len(v4_text(10, 0, 0, 6))
    prefix = "\\protocol\\71"
    fits = prefix + "a" * (LIMIT - 5 - ip_len - len(prefix))
    refused = prefix + "a" * (LIMIT - 4 - ip_len - len(prefix))
    s.packet(2000, 2000, v4(10, 0, 0, 6), v4_text(10, 0, 0, 6),
             oob(connect_line(fits)))
    s.packet(2100, 2100, v4(10, 0, 0, 6), v4_text(10, 0, 0, 6),
             oob(connect_line(refused)))
    streams.append(("q6-edges", s))


def random_stream(seed: int) -> Stream:
    """Broad coverage: every question, every address kind, flood bursts,
    browser replies, rcon good/bad/flooded, bans at connect, and game traffic."""
    import random
    rng = random.Random(seed)
    s = Stream()
    s.setting(protocol=71, legacy=rng.choice([0, 68]), recon=rng.choice([0, 30]),
              rcon="secret", serverinfo="\\sv_hostname\\idt3\\mapname\\oa_ctf2",
              minping=rng.choice([0.0, 50.0]), maxping=rng.choice([0.0, 400.0]),
              single=rng.choice([0, 0, 1]))
    s.authorize(v4(10, 0, 0, 9) if rng.random() < 0.5 else None,
                standalone=rng.choice([0, 0, 1]))
    s.line(f"ban 2 {'0a0000'}{'0' * 26} 24 0")  # 10.0.0.0/24 ban (family v4)
    s.seat(0, True, v4(10, 0, 0, 1), 1111, -50000, present=1, name="alpha")
    s.seat(1, True, v4(10, 0, 0, 2), 2222, -90000, present=1, bot=1, name="bot")
    s.rand([rng.randrange(0, 1 << 15) for _ in range(12)])
    clock = 1000
    words = ["getstatus", "getinfo", "getchallenge", "connect", "ipAuthorize", "rcon", "disconnect", "hello"]
    for _ in range(60):
        clock += rng.choice([1, 5, 20, 250])
        kind = rng.random()
        a = rng.choice([1, 10, 192])
        from_peer = v4(a, 0, 0, rng.randrange(1, 4)) if kind < 0.7 else (
            v6("00" * 15 + "01") if kind < 0.85 else peer(KIND_LOOPBACK))
        text = v4_text(a, 0, 0, 1) if kind < 0.7 else ("localhost" if kind >= 0.85 else "[::1]:27960")
        word = rng.choice(words)
        if word == "connect":
            body = connect_line(userinfo(rng.randrange(0, 1 << 15), rng.randrange(0, 65536),
                                         protocol=rng.choice([71, 71, None]),
                                         pad=rng.choice([0, 120, 300])))
        elif word == "rcon":
            body = f"rcon {rng.choice(['secret', 'wrong'])} status\n"
        elif word == "ipAuthorize":
            body = f"ipAuthorize {rng.randrange(0, 1 << 15)} {rng.choice(['accept', 'deny', 'demo', 'unknown'])} banned\n"
        elif word == "getstatus" or word == "getinfo":
            body = f"{word} {'x' * rng.randrange(0, 40)}\n"
        else:
            body = f"{word} {rng.randrange(0, 1 << 15)} {GAME}\n"
        s.packet(clock, clock, from_peer, text, oob(body))
        if rng.random() < 0.1:  # game traffic: sequence, qport, payload
            qport = rng.choice([1111, 2222, 9999])
            data = (rng.randrange(0, 1 << 20)).to_bytes(4, "little") + qport.to_bytes(2, "little") + b"\x00" * 8
            s.packet(clock, clock, v4(10, 0, 0, 1), "10.0.0.1:27960", data)
    return s


def generate_streams(out: Path, seed: int) -> list[Path]:
    """Every question, every address kind, flood bursts, the challenge
    lifecycle, browser replies, rcon good/bad/flooded, bans at connect, and
    the authorize path (com_standalone 0; resolver resolved/failed/timed out).
    Q1–Q6 are written as explicit cases (README)."""
    named: list[tuple[str, Stream]] = []
    q1_authorize(named)
    q2_q3_accept(named)
    q4_quick_reject(named)
    q5_compat(named)
    q6_edges(named)
    for seed_i in range(seed, seed + 4):
        named.append((f"random-{seed_i}", random_stream(seed_i)))
    out.mkdir(parents=True, exist_ok=True)
    paths = []
    for name, stream in named:
        path = out / f"{name}.stream"
        path.write_text(stream.text())
        paths.append(path)
    return paths


def build_c(out: Path, env) -> list:
    """driver.c over the IDT3_C_* reference arms, extracted by marker."""
    raise NotImplementedError("M2.2")


def build_stub(out: Path, env) -> list:
    """driver.c with a Lobby that does nothing (the negative test)."""
    raise NotImplementedError("M2.2")


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse pattern),
    never the binder."""
    raise NotImplementedError("M2.2 (blocked: escalation D1, drive.rs facts)")


def run(program: list, stream: Path, fault=0) -> list[str]:
    raise NotImplementedError("M2.2")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--seed", type=int, default=4242)
    args = ap.parse_args()
    streams = generate_streams(args.out.resolve() / "streams", args.seed)
    print(f"wrote {len(streams)} streams")
    raise NotImplementedError("M2.2 (blocked: escalation D1, drive.rs facts)")


if __name__ == "__main__":
    sys.exit(main())
