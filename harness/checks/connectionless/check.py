#!/usr/bin/env python3
"""Connectionless check: rust/server's Lobby (server::Lobby, driven by
drive.rs as the host) against the stock server's connectionless path, the
reference arms of sv_main.c and sv_client.c built natively with stubs
(driver.c). Both read the same generated datagram streams and print every
console line, every packet sent, the game traffic routed, the connect that
goes on, the rcon command run and the rand() draws, per datagram. The lines
have to be equal. --negative-test also shows that a lobby that does nothing
(driver.c with stub.c) and each fault in drive.rs are caught.

The Rust arm is a generated Cargo package over rust/server, never the
binder (README.md, "Re-rooting pattern").
"""
import argparse
import os
import random
import shutil
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
CODE = ROOT / "engine" / "code"

OOB = b"\xff\xff\xff\xff"
KIND_BOT, KIND_LOOPBACK, KIND_BROADCAST, KIND_IP, KIND_IP6, KIND_MULTICAST6 = 1, 2, 3, 4, 5, 6
GAME = "baseoa"
LIMIT = 1024  # MAX_INFO_STRING

# Every kind of outcome has to occur somewhere, or not enough was tested.
OUTCOMES = """
    infoResponse|statusResponse|challengeResponse|Game mismatch|SVC_Info: rate limit from
    SVC_Info: rate limit exceeded|SV_GetChallenge: rate limit exceeded|SVC_RemoteCommand: rate limit from|SVC_Status: rate limit from
    SVC_RemoteCommand: rate limit exceeded|console note Rcon from|Bad rcon from|No rconpassword set
    Bad rconpassword|exec |You are banned|Server uses protocol version|reconnect rejected
    Userinfo string length exceeded|No or bad challenge|for high pings only|for low pings only
    connecting with|compat=1|compat=0|getIpAuthorize|console note Resolving|resolved to
    Couldn't resolve auth server address|authorize server timed out|sending getIpAuthorize
    not from authorize server|challenge not found|not a demo server|CD key in use|game |fixing up a translated port
    bad address type|bad connectionless packet|SV packet|draws 2""".replace(
    "\n", "|").split("|")


def environment():
    """PATH with emcc and cargo; the gate does not source emsdk for checks."""
    extra = [Path.home() / ".cargo" / "bin"]
    for emsdk in (Path.home() / ".emsdk", Path.home() / "workspace" / "emsdk"):
        extra += [emsdk, emsdk / "upstream" / "emscripten"]
    env = dict(os.environ)
    env["PATH"] = os.pathsep.join([*map(str, extra), env["PATH"]])
    return env


# --- the reference arms, extracted by their markers ------------------------

def between(text: str, start: str, end: str, keep_end=True) -> str:
    a = text.index(start)
    b = text.index(end, a)
    return text[a:b + (len(end) if keep_end else 0)]


def function(text: str, signature: str) -> str:
    return between(text, signature, "\n}\n")


def region(out: Path) -> Path:
    """sv_main.c from the flood book to SV_PacketEvent (IDT3_C_FLOOD, _BROWSER,
    _RCON, _ROUTE); sv_client.c from SV_GetChallenge to "newcl = &temp" in
    SV_DirectConnect (IDT3_C_CHALLENGES, _BANS); the challenge forget of
    SV_DropClient; the address comparisons of net_ip.c."""
    main_c = (CODE / "server" / "sv_main.c").read_text()
    client_c = (CODE / "server" / "sv_client.c").read_text()
    net_c = (CODE / "qcommon" / "net_ip.c").read_text()
    parts = [function(net_c, "qboolean NET_CompareBaseAdrMask(netadr_t a, netadr_t b, int netmask)"),
             function(net_c, "qboolean NET_CompareBaseAdr (netadr_t a, netadr_t b)"),
             function(net_c, "qboolean\tNET_CompareAdr (netadr_t a, netadr_t b)"),
             between(main_c, "#ifdef IDT3_C_FLOOD // idtech3-wasm: reference only; the book",
                     "#endif // IDT3_C_ROUTE")]
    connect = between(client_c, "void SV_GetChallenge(netadr_t from)\n{", "\tnewcl = &temp;\n", keep_end=False)
    parts.append(connect + "#ifdef LEGACY_PROTOCOL\n\tDriverConnected( userinfo, qport, challenge, compat );\n"
                 "#else\n\tDriverConnected( userinfo, qport, challenge, 0 );\n#endif\n}\n")
    drop = client_c[client_c.index("void SV_DropClient( client_t *drop, const char *reason ) {"):]
    forget = between(drop, "#ifdef IDT3_C_CHALLENGES // idtech3-wasm: reference only\n\tif ( !isBot ) {",
                     "#else", keep_end=False)
    parts.append("static void DriverForget( client_t *drop ) {\n\tint i;\n\tchallenge_t *challenge;\n"
                 "\tconst qboolean isBot = drop->netchan.remoteAddress.type == NA_BOT;\n"
                 + forget + "#endif\n}\n")
    path = out / "region.c"
    path.write_text("\n".join(parts))
    return path


C_FLAGS = ["-DIDT3_C_FLOOD", "-DIDT3_C_BROWSER", "-DIDT3_C_RCON", "-DIDT3_C_ROUTE",
           "-DIDT3_C_CHALLENGES", "-DIDT3_C_BANS", "-DUSE_VOIP"]


def build_c(out: Path, env, name="c", part=None, standalone=False) -> list:
    """driver.c over the IDT3_C_* reference arms, extracted by marker, with
    the engine's own message reader, Huffman coder, tokenizer and info
    strings (msg.c, huffman.c, cmd.c, q_shared.c)."""
    module = out / f"{name}{'-standalone' if standalone else ''}.js"
    q = CODE / "qcommon"
    subprocess.run(
        ["emcc", "-O2", "-DNDEBUG", "-w", "-I", str(CODE), f'-DREGION="{part or region(out)}"',
         *C_FLAGS, *(["-DSTANDALONE"] if standalone else []),
         str(HERE / "driver.c"), *(str(q / f) for f in ("msg.c", "huffman.c", "cmd.c", "q_shared.c", "q_math.c")),
         "-Wl,--wrap=Cmd_ExecuteString",
         "-o", str(module), "-sSTACK_SIZE=1MB", "-sALLOW_MEMORY_GROWTH", "-sENVIRONMENT=node", "-sNODERAWFS",
         "-sERROR_ON_UNDEFINED_SYMBOLS=0", "-sWARN_ON_UNDEFINED_SYMBOLS=0"],
        env=env, check=True)
    return ["node", str(module)]


def build_stub(out: Path, env) -> dict:
    """driver.c with a Lobby that does nothing (the negative test)."""
    return {s: build_c(out, env, "stub", HERE / "stub.c", s) for s in (False, True)}


def build_rust(out: Path, env) -> list:
    """A generated Cargo package over rust/server (material-parse pattern),
    never the binder. Written under --out because it is no part of the
    engine, and tools/check-rust-guardrails.py wants to know every one that is."""
    package = out / "drive"
    package.mkdir(exist_ok=True)
    (package / "Cargo.toml").write_text(f"""
[package]
name = "drive"
version = "0.0.0"
edition = "2024"
[[bin]]
name = "drive"
path = "{HERE / 'drive.rs'}"
[dependencies]
server = {{ package = "idt3-server", path = "{ROOT / 'rust' / 'server'}" }}
[workspace]
""")
    # The versions of the engine, and its compiler (by working directory)
    shutil.copyfile(ROOT / "rust" / "Cargo.lock", package / "Cargo.lock")
    subprocess.run(["cargo", "build", "--release", "--quiet", "--manifest-path", str(package / "Cargo.toml"),
                    "--target-dir", str(package / "target")], cwd=ROOT / "rust", env=env, check=True)
    return [str(package / "target" / "release" / "drive")]


def run(program: list, stream: Path, fault=0) -> list[str]:
    r = subprocess.run([*program, str(stream), *([str(fault)] if fault else [])], capture_output=True)
    text = r.stdout.decode("latin-1")
    if r.returncode or not text.endswith("done\n"):
        raise SystemExit(f"{program} {stream.name} fault {fault} failed:\n{text[-800:]}"
                         f"{r.stderr.decode('latin-1')[-2000:]}")
    return text.splitlines()


# --- peers, datagrams, streams ----------------------------------------------

def peer(kind: int, addr: str = "-", port: int = 27960, scope: int = 0) -> str:
    """A peer token, KIND:ADDR:PORT:SCOPE (README)."""
    return f"{kind}:{addr}:{port}:{scope}"


def v4(a: int, b: int, c: int, d: int, port: int = 27960) -> str:
    return peer(KIND_IP, f"{a:02x}{b:02x}{c:02x}{d:02x}", port)


def v4_text(a: int, b: int, c: int, d: int, port: int = 27960) -> str:
    return f"{a}.{b}.{c}.{d}:{port}"


def v6(last: int, port: int = 27960, scope: int = 0) -> str:
    return peer(KIND_IP6, "fe80" + "00" * 13 + f"{last:02x}", port, scope)


def v6_text(last: int, port: int = 27960) -> str:
    return f"[fe80::{last:x}]:{port}"


LOOPBACK = peer(KIND_LOOPBACK, port=0)
BOT = peer(KIND_BOT, port=0)


def hexs(text) -> str:
    data = text.encode("latin-1") if isinstance(text, str) else bytes(text)
    return data.hex() or "-"


def issue_number(first: int, second: int, now: int) -> int:
    """The challenge number getchallenge gives (E1): ((r1 << 16) ^ r2) ^ time."""
    fresh = ((first << 16) ^ second) & 0xFFFFFFFF
    return ((fresh ^ (now & 0xFFFFFFFF)) + 2**31) % 2**32 - 2**31


def userinfo(challenge: int, qport: int, protocol: int | None = 71, name: str = "player",
             extra: str = "") -> str:
    """A realistic connect userinfo, 100 bytes or more (M2.1b: the Huffman
    sender only round-trips texts that long)."""
    text = f"\\protocol\\{protocol}" if protocol is not None else ""
    text += (f"\\challenge\\{challenge}\\qport\\{qport}\\name\\{name}\\rate\\25000\\snaps\\20"
             f"\\model\\sarge/default\\headmodel\\sarge/default\\color1\\4\\color2\\5{extra}")
    return text


def connect_text(info: str) -> str:
    """What CL_CheckForResend sends (no newline), squeezed by NET_OutOfBandData."""
    return f'connect "{info}"'


class Stream:
    """Builds one stream file's lines (README format)."""

    def __init__(self, build="authorize"):
        self.lines: list[str] = [f"build {build}"]

    def line(self, text: str):
        self.lines.append(text)

    def setting(self, *, protocol=71, legacy=0, single=0, rcon="secret", serverinfo="", minping=0.0,
                maxping=0.0, recon=0, gamename=GAME, hostname="idt3 test", mapname="oa_ctf2", voice="",
                game="", private=0, gametype=0, pure=1, needpass=0, standalone=0, authserver=None,
                resolve=None, strict="", maxclients=8):
        self.line("setting")
        for key, value in (("maxclients", maxclients), ("protocol", protocol), ("legacy", legacy),
                           ("single", single), ("minping", minping), ("maxping", maxping), ("recon", recon),
                           ("private", private), ("gametype", gametype), ("pure", pure),
                           ("needpass", needpass), ("standalone", standalone),
                           ("authserver", authserver or "none"), ("resolve", resolve or "none")):
            self.line(f"{key} {value}")
        for key, value in (("rcon", rcon), ("serverinfo", serverinfo), ("gamename", gamename),
                           ("hostname", hostname), ("mapname", mapname), ("voice", voice), ("game", game),
                           ("strict", strict)):
            self.line(f"{key} {hexs(value)}")

    def seat(self, index, state, peer_token, qport, last=0, score=0, ping=0, name="p"):
        self.line(f"seat {index} {state} {peer_token} {qport} {last} {score} {ping} {hexs(name)}")

    def ban(self, peer_token, subnet, exception=0):
        self.line(f"ban {peer_token} {subnet} {exception}")

    def rand(self, values):
        self.line("rand " + " ".join(str(v) for v in values))

    def packet(self, ms, time, from_peer, from_text, data: bytes, lan=0):
        self.line(f"packet ms={ms} time={time} from={from_peer} lan={lan} "
                  f"text={hexs(from_text)} bytes={data.hex() or '-'}")

    def ask(self, ms, time, from_peer, from_text, text: str, lan=0):
        self.packet(ms, time, from_peer, from_text, OOB + text.encode("latin-1"), lan)

    def connect(self, ms, time, from_peer, from_text, info: str, lan=0):
        """A squeezed connect: check.py turns `squeeze=` into bytes (D4)."""
        self.line(f"packet ms={ms} time={time} from={from_peer} lan={lan} "
                  f"text={hexs(from_text)} squeeze={hexs(connect_text(info))}")

    def text(self) -> str:
        return "\n".join(self.lines) + "\n"


# --- the explicit cases: the M2.1b audit's Q1-Q6 ---------------------------

AUTH = v4(10, 0, 0, 9)


def q1_authorize(streams):
    """Q1: the authorize decision (asked only for a non-LAN IPv4 when not
    standalone), the 5000 ms boundary, and the resolver (resolved, failed)."""
    s = Stream()
    s.setting(authserver=AUTH)
    s.rand([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])
    s.ask(1000, 1000, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1), f"getchallenge 111 {GAME}")           # asked
    s.ask(1200, 1000, v4(10, 0, 0, 2), v4_text(10, 0, 0, 2), f"getchallenge 222 {GAME}", lan=1)    # LAN
    s.ask(1400, 1000, v6(1), v6_text(1), f"getchallenge 333 {GAME}")                                # IPv6
    s.setting(authserver=AUTH, standalone=1)
    s.ask(1600, 1000, v4(10, 0, 0, 3), v4_text(10, 0, 0, 3), f"getchallenge 444 {GAME}")           # standalone
    s.setting(authserver=AUTH)
    s.ask(2000, 1000, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4), f"getchallenge 555 {GAME}")
    s.ask(3000, 6000, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4), f"getchallenge 556 {GAME}")           # 5000: asked
    s.ask(4000, 6001, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4), f"getchallenge 557 {GAME}")           # 5001: timed out
    # The resolver: unresolved, resolved once and remembered, then never.
    s.setting(authserver=None, resolve=v4(10, 0, 0, 9, 1))
    s.ask(5000, 7000, v4(10, 0, 0, 5), v4_text(10, 0, 0, 5), f"getchallenge 1 {GAME}")
    s.ask(5100, 7100, v4(10, 0, 0, 6), v4_text(10, 0, 0, 6), f"getchallenge 2 {GAME}")
    s.ask(5200, 7200, v4(10, 0, 0, 9, 7), v4_text(10, 0, 0, 9, 7), "ipAuthorize 0 unknown")
    s.setting(authserver=None, resolve=None)
    s.ask(6000, 8000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), f"getchallenge 3 {GAME}")
    s.ask(6100, 8100, v4(10, 0, 0, 9), v4_text(10, 0, 0, 9), "ipAuthorize 0 accept")               # no server
    streams.append(("q1-authorize", s))


def q2_q3_accept(streams):
    """Q2: accept replies with com_protocol (71), not the browser's 68.
    Q3: an accept keeps the entry, so the connect after it is admitted.
    A1: a connect with 68 is compat, with 70 the reply names 71."""
    s = Stream()
    s.setting(legacy=68, authserver=AUTH)
    s.rand([7, 9, 11, 13, 17, 19])
    number = issue_number(7, 9, 1000)
    s.ask(1000, 1000, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1), f"getchallenge 42 {GAME}")
    s.ask(1500, 1100, v4(10, 0, 0, 9, 5), v4_text(10, 0, 0, 9, 5), f"ipAuthorize {number} accept")
    s.connect(2000, 1200, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1), userinfo(number, 1234, protocol=68))
    s.ask(2100, 1300, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1), f"getinfo xyz")
    s.connect(2200, 1400, v4(10, 0, 0, 1), v4_text(10, 0, 0, 1), userinfo(number, 1234, protocol=70))
    # demo, unknown (with and without a reason), a refusal, a stale number, a stranger
    second = issue_number(11, 13, 3000)
    s.ask(3000, 3000, v4(10, 0, 0, 2), v4_text(10, 0, 0, 2), f"getchallenge 43 {GAME}")
    s.ask(3100, 3100, v4(10, 0, 0, 9), v4_text(10, 0, 0, 9), f"ipAuthorize {second} demo")
    s.connect(3200, 3200, v4(10, 0, 0, 2), v4_text(10, 0, 0, 2), userinfo(second, 1))
    third = issue_number(17, 19, 4000)
    s.ask(4000, 4000, v4(10, 0, 0, 3), v4_text(10, 0, 0, 3), f"getchallenge -44 {GAME}")
    s.ask(4100, 4100, v4(10, 0, 0, 9), v4_text(10, 0, 0, 9), f"ipAuthorize {third} unknown")
    s.ask(4200, 4200, v4(10, 0, 0, 9), v4_text(10, 0, 0, 9), f"ipAuthorize {third} accept")
    s.ask(4300, 4300, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8), f"ipAuthorize {third} accept")
    s.rand([21, 23])
    s.ask(4400, 4400, v4(10, 0, 0, 4), v4_text(10, 0, 0, 4), f"getchallenge 45 {GAME}")
    s.ask(4500, 4500, v4(10, 0, 0, 9), v4_text(10, 0, 0, 9),
          f"ipAuthorize {issue_number(21, 23, 4400)} banned \"CD key in use\"")
    streams.append(("q2-q3-accept-protocol", s))


def q4_quick_reject(streams):
    """Q4: the quick reject. Seat 0 matches by port and is not recent, seat 1
    matches by qport or port and is recent: the first match decides and
    breaks (1); a qport-only match (2); a port-only match (3). A free bot
    seat draws no complaint, an in-use one does (4)."""
    s = Stream()
    s.setting(recon=30, standalone=1)
    t = 100000
    s.seat(0, 4, v4(10, 0, 0, 5), 1, 0)
    s.seat(1, 4, v4(10, 0, 0, 5, 27962), 5, t - 100)
    s.seat(2, 0, BOT, 0, 0)
    s.seat(3, 4, BOT, 0, 0, name="bot")
    s.connect(t, t, v4(10, 0, 0, 5), v4_text(10, 0, 0, 5), userinfo(0, 5))
    s.connect(t + 1, t + 1, v4(10, 0, 0, 5, 27964), v4_text(10, 0, 0, 5, 27964), userinfo(0, 5))
    s.connect(t + 2, t + 2, v4(10, 0, 0, 5, 27962), v4_text(10, 0, 0, 5, 27962), userinfo(0, 9))
    s.connect(t + 3, t + 3, BOT, "bot", userinfo(0, 2))
    s.connect(t + 40000, t + 40000, v4(10, 0, 0, 5, 27962), v4_text(10, 0, 0, 5, 27962), userinfo(0, 9))
    streams.append(("q4-quick-reject", s))


def q5_compat(streams):
    """Q5: legacy 0, a connect without a protocol key is refused, not compat."""
    s = Stream()
    s.setting(legacy=0, standalone=1)
    s.connect(1000, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(0, 3, protocol=None))
    s.connect(1100, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(0, 3, protocol=0))
    s.connect(1200, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(0, 3, protocol=71))
    s.setting(legacy=68, standalone=1)
    s.connect(1300, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(0, 3, protocol=None))
    s.connect(1400, 1000, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(0, 3, protocol=68))
    streams.append(("q5-compat", s))


def q6_edges(streams):
    """Q6: a LAN connect under minping is admitted (the ping limits skip LAN);
    the userinfo length boundary (ip + userinfo + 4 at 1023 fits, 1024 is
    refused); a negative theirs; both ping refusals and the silent repeat."""
    s = Stream()
    s.setting(minping=1000, maxping=0, standalone=1)
    s.rand([0, 0, 0, 1, 2, 3, 4, 5])
    lan = issue_number(0, 0, 1000)
    s.ask(1000, 1000, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8), f"getchallenge 5 {GAME}", lan=1)
    s.ask(1100, 1100, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), f"getchallenge -9 {GAME}")
    s.connect(1200, 1200, v4(10, 0, 0, 8), v4_text(10, 0, 0, 8), userinfo(lan, 4), lan=1)
    low = issue_number(0, 1, 1100)
    s.connect(1300, 1300, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(low, 4))   # too low
    s.connect(1400, 1400, v4(10, 0, 0, 7), v4_text(10, 0, 0, 7), userinfo(low, 4))   # silent
    s.setting(minping=0, maxping=50, standalone=1)
    s.rand([6, 7])
    high = issue_number(6, 7, 2000)
    s.ask(2000, 2000, v6(3), v6_text(3), f"getchallenge 6 {GAME}")
    s.connect(2100, 2100, v6(3), v6_text(3), userinfo(high, 4))                      # too high
    s.connect(2101, 2101, v6(3, 27961), v6_text(3, 27961), userinfo(high, 4))        # another port
    ip = v4_text(10, 0, 0, 6)
    prefix = "\\protocol\\71"
    fits = prefix + "a" * (LIMIT - 5 - len(ip) - len(prefix))
    refused = prefix + "a" * (LIMIT - 4 - len(ip) - len(prefix))
    s.connect(3000, 3000, v4(10, 0, 0, 6), ip, fits)
    s.connect(3100, 3100, v4(10, 0, 0, 6), ip, refused)
    s.connect(3200, 3200, LOOPBACK, "loopback", fits)
    s.connect(3300, 3300, LOOPBACK, "loopback", userinfo(0, 1, extra="\\x\\semi;colon"))
    streams.append(("q6-edges", s))


# --- broad coverage ----------------------------------------------------------

WORDS = ["getstatus", "getinfo", "GetInfo", "getchallenge", "connect", "ipAuthorize", "rcon", "RCON",
         "disconnect", "hello", ""]


def random_stream(seed: int, build: str) -> Stream:
    """Every question, every address kind, flood bursts, browser replies,
    rcon good/bad/flooded, bans at connect, the challenge lifecycle, forget
    and clear, game traffic with translated ports."""
    rng = random.Random(seed)
    s = Stream(build)

    seats = []

    def setting():
        nonlocal seats
        legacy = 0 if build == "standalone" else rng.choice([0, 68])
        s.setting(legacy=legacy, recon=rng.choice([0, 3]), rcon=rng.choice(["secret", ""]),
                  serverinfo=rng.choice(["\\sv_hostname\\idt3\\mapname\\oa_ctf2", "\\g_gametype\\0"]),
                  minping=rng.choice([0.0, 0.0, 30.0]), maxping=rng.choice([0.0, 0.0, 400.5]),
                  single=rng.choice([0, 0, 0, 1]), private=rng.choice([0, 1]), gametype=rng.choice([0, 3]),
                  needpass=rng.choice([0, 1]), voice=rng.choice(["", "opus"]), game=rng.choice(["", "oax"]),
                  hostname=rng.choice(["idt3 test", "semi;colon", "q\"uote"]),
                  standalone=rng.choice([0, 0, 1]),
                  authserver=rng.choice([AUTH, None]), resolve=rng.choice([AUTH, None]),
                  strict=rng.choice(["", "1"]), maxclients=rng.choice([4, 8]))
        seats = []
        for i in range(rng.choice([2, 3, 4])):
            kind = rng.random()
            p = (v4(10, 0, 0, rng.randrange(1, 4), rng.choice([27960, 27961])) if kind < 0.6 else
                 v6(rng.randrange(1, 3)) if kind < 0.8 else BOT if kind < 0.9 else LOOPBACK)
            q = rng.choice([1111, 2222, 3333])
            s.seat(i, rng.choice([0, 1, 2, 4, 4]), p, q, rng.randrange(-5000, 2000),
                   rng.randrange(-5, 30), rng.randrange(0, 999), rng.choice(["alpha", "bot", "^1red", "x"]))
            seats.append((p, q))
        for _ in range(rng.choice([0, 1, 2])):
            # subnets valid for the family: the lobby owns the list and a saved
            # list repairs the others (M2.4b)
            who, subnets = rng.choice([(v4(10, 0, 0, 0), [8, 24, 32]), (v4(192, 168, 0, 0), [8, 24, 32]),
                                       (v6(0), [64, 128]), (LOOPBACK, [8, 24, 32, 64, 128, -1])])
            s.ban(who, rng.choice(subnets), rng.choice([0, 0, 1]))

    def sender():
        kind = rng.random()
        if kind < 0.55:
            a, d, port = rng.choice([10, 192]), rng.randrange(1, 5), rng.choice([27960, 27961])
            return v4(a, 168 if a == 192 else 0, 0, d, port), v4_text(a, 168 if a == 192 else 0, 0, d, port)
        if kind < 0.75:
            last, port = rng.randrange(1, 4), rng.choice([27960, 27961])
            return v6(last, port, rng.choice([0, 0, 2])), v6_text(last, port)
        if kind < 0.85:
            return LOOPBACK, "loopback"
        if kind < 0.92:
            return BOT, "bot"
        return peer(rng.choice([KIND_BROADCAST, KIND_MULTICAST6]), port=27960), ""

    setting()
    clock = 1000
    issued = []  # (peer, text, number) of getchallenges whose draws are known
    for step in range(500):
        clock += rng.choice([0, 1, 5, 20, 90, 250, 1200])
        time = clock + rng.choice([0, 0, 7])
        roll = rng.random()
        if roll < 0.02:
            setting()
            continue
        if roll < 0.03:
            s.line("clear")
            continue
        if roll < 0.04 and seats:
            s.line(f"forget {rng.choice(seats)[0]}")
            continue
        from_peer, text = sender()
        networked = from_peer.split(":")[0] in ("2", "4", "5")
        lan = int(rng.random() < 0.15)
        if roll < 0.15 and seats:  # game traffic, often from a seat's address with another port
            p, q = rng.choice(seats)
            if rng.random() < 0.7:
                from_peer, text = p, ""
                if rng.random() < 0.4 and p.split(":")[0] in ("4", "5"):
                    kind, addr, port, scope = p.split(":")
                    from_peer = f"{kind}:{addr}:{int(port) + 3}:{scope}"
            qport = rng.choice([q, q, q + 65536, 9999])
            data = rng.randrange(0, 1 << 31).to_bytes(4, "little") + (qport & 0xFFFF).to_bytes(2, "little")
            data += bytes(rng.randrange(0, 256) for _ in range(rng.randrange(0, 12)))
            if rng.random() < 0.1:
                data = data[:rng.randrange(0, 6)]
            s.packet(clock, time, from_peer, text if text else "x", data, lan)
            continue
        if roll < 0.22:  # a burst from one address, or from many at once
            many = rng.random() < 0.5
            word = rng.choice(["getinfo", "getstatus", "getchallenge", "rcon wrong status", "rcon secret status"])
            if word == "getchallenge" and not networked:
                word = "getinfo"
            for i in range(rng.randrange(9, 14)):
                p, t = (v4(172, 16, i, 1), v4_text(172, 16, i, 1)) if many else (from_peer, text)
                s.ask(clock, time, p, t, word + ("" if "rcon" in word else f" {i} {GAME}"), lan)
            continue
        if roll < 0.35 and networked:  # the challenge lifecycle
            a, b = rng.randrange(0, 1 << 15), rng.randrange(0, 1 << 15)
            s.rand([a, b])
            s.ask(clock, time, from_peer, text, f"getchallenge {rng.randrange(-99, 99999)} "
                  + rng.choice([GAME, GAME, GAME, "", "other"]), lan)
            issued.append((from_peer, text, issue_number(a, b, time), lan))
            continue
        if roll < 0.5 and issued:
            p, t, number, l = rng.choice(issued)
            if rng.random() < 0.2:
                number += 1
            if rng.random() < 0.15:
                s.ask(clock, time, AUTH, v4_text(10, 0, 0, 9), f"ipAuthorize {number} "
                      + rng.choice(["accept", "demo", "unknown", "deny reason", "ACCEPT"]))
                continue
            info = userinfo(number, rng.choice([1111, 2222, 4444]), protocol=rng.choice([71, 71, 68, None]),
                            name=rng.choice(["player", "a;b"]))
            s.connect(clock, time, p, t, info, l)
            continue
        word = rng.choice(WORDS)
        if word == "getchallenge" and not networked:
            word = "getstatus"
        if word.lower() == "connect":
            info = userinfo(rng.randrange(0, 1 << 15), rng.randrange(0, 65536), protocol=rng.choice([71, 68]))
            if rng.random() < 0.2:  # raw: decoded as garbage by both
                s.ask(clock, time, from_peer, text, connect_text(info), lan)
            else:
                s.connect(clock, time, from_peer, text, info, lan)
            continue
        if word.lower() == "rcon":
            body = f"{word} {rng.choice(['secret', 'wrong', '', '\"secret\"'])} " \
                   f"{rng.choice(['status', 'map  oa_dm1', 'kick all', ''])}"
        elif word == "ipAuthorize":
            body = f"ipAuthorize {rng.randrange(-5, 1 << 15)} {rng.choice(['accept', 'demo', 'unknown', 'no'])}"
        elif word in ("getstatus", "getinfo", "GetInfo"):
            body = f"{word} {'x' * rng.choice([0, 5, 128, 129])}"
        else:
            body = f"{word} {rng.randrange(0, 1 << 15)} {GAME}"
        data = OOB + body.encode()
        if rng.random() < 0.05:
            data = data[:rng.randrange(0, len(data))]
        s.packet(clock, time, from_peer, text, data, lan)
    return s


def generate_streams(out: Path, seed: int, squeeze: list) -> list[Path]:
    """Every question, every address kind, flood bursts, the challenge
    lifecycle, browser replies, rcon good/bad/flooded, bans at connect, and
    the authorize path (com_standalone 0; resolver resolved/failed/timed
    out). Q1-Q6 are written as explicit cases (README). Squeezed connects
    are turned into bytes by `squeeze` (driver.c, D4)."""
    named = []
    q1_authorize(named)
    q2_q3_accept(named)
    q4_quick_reject(named)
    q5_compat(named)
    q6_edges(named)
    for i, build in enumerate(["authorize", "authorize", "authorize", "authorize", "standalone", "standalone"]):
        named.append((f"random-{seed + i}-{build}", random_stream(seed + i, build)))

    texts = [line.split("squeeze=")[1] for _, st in named for line in st.lines if "squeeze=" in line]
    r = subprocess.run([*squeeze, "squeeze"], input="\n".join(texts) + "\n", capture_output=True, text=True,
                       check=True)
    squeezed = iter(r.stdout.split())
    out.mkdir(parents=True, exist_ok=True)
    paths = []
    for name, st in named:
        lines = [line.split("squeeze=")[0] + "bytes=" + next(squeezed) if "squeeze=" in line else line
                 for line in st.lines]
        path = out / f"{name}.stream"
        path.write_text("\n".join(lines) + "\n")
        paths.append(path)
    return paths


def program_for(programs: dict, stream: Path) -> list:
    return programs[stream.read_text().startswith("build standalone")]


def by_packet(lines: list[str]) -> list[list[str]]:
    groups = [[]]
    for line in lines:
        if line.startswith("packet "):
            groups.append([])
        groups[-1].append(line)
    return groups


def compare(expected: list[str], got: list[str]) -> list[str]:
    """The packets whose lines differ, each with both arms' lines."""
    found = []
    a, b = by_packet(expected), by_packet(got)
    for x, y in zip(a, b):
        if x != y:
            found.append(x[0] + "\n" + "".join(f"      C    {line[:200]}\n" for line in x[1:])
                         + "".join(f"      Rust {line[:200]}\n" for line in y[1:]))
    if len(a) != len(b):
        found.append(f"{len(a)} packets != {len(b)} packets")
    return found


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, default=ROOT / "harness/out/connectionless")
    ap.add_argument("--negative-test", action="store_true")
    ap.add_argument("--seed", type=int, default=4242)
    args = ap.parse_args()
    out, env = args.out.resolve(), environment()
    out.mkdir(parents=True, exist_ok=True)

    with ThreadPoolExecutor(4) as pool:
        part = region(out)
        c = {s: pool.submit(build_c, out, env, "c", part, s) for s in (False, True)}
        rust = pool.submit(build_rust, out, env)
        stub = pool.submit(build_stub, out, env) if args.negative_test else None
        c = {s: f.result() for s, f in c.items()}
        rust = rust.result()
        streams = generate_streams(out / "streams", args.seed, c[False])

        expected = list(pool.map(lambda st: run(program_for(c, st), st), streams))
        got = list(pool.map(lambda st: run(rust, st), streams))
        ok = True
        packets = 0
        for stream, e, g in zip(streams, expected, got):
            (out / f"{stream.stem}.c.txt").write_text("\n".join(e) + "\n", encoding="latin-1")
            (out / f"{stream.stem}.rust.txt").write_text("\n".join(g) + "\n", encoding="latin-1")
            found = compare(e, g)
            packets += sum(line.startswith("packet ") for line in e)
            print(f"{stream.stem}: {len(e)} lines, {len(found)} differences")
            for line in found[:8]:
                print("  ", line)
            ok &= not found
        text = "\n".join(line for e in expected for line in e)
        absent = [o.strip() for o in OUTCOMES if o.strip() and o.strip() not in text]
        print(f"{packets} datagrams in {len(streams)} streams")
        if absent:
            print(f"not enough was tested: no {absent}")
            ok = False

        if args.negative_test:
            stub = stub.result()
            nothing = [run(program_for(stub, st), st) for st in streams]
            caught = any(compare(e, n) for e, n in zip(expected, nothing))
            print("negative test, lobby that does nothing:", "caught" if caught else "MISSED")
            ok &= caught
            faults = int(subprocess.run([*rust, "--faults"], capture_output=True, check=True).stdout)

            def spoiled(fault):
                return any(compare(e, run(rust, st, fault)) for e, st in zip(expected, streams))
            seen = list(pool.map(spoiled, range(1, faults + 1)))
            missed = [f for f, s in enumerate(seen, 1) if not s]
            print(f"negative test, faults: {faults - len(missed)} of {faults} caught"
                  + (f", missed {missed}" if missed else ""))
            ok &= not missed
    print("CONNECTIONLESS CHECK:", "PASS" if ok else "FAIL")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
