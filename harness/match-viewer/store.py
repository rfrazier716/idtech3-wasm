#!/usr/bin/env python3
"""Core store for the match viewer: load, query, summary (issue #18).

Layered headless backend for agent use: this module is the core
library (no HTTP, no session state), viewer.py CLI wraps it for
shell agents, server.py wraps it as REST + presentation. Same
functions, same SQL, same numbers in all three.

Matches are traces, bots are tracks, every panel is a SQL slice.
The deployment contains NO match data: matches load at runtime
from the site or API (POST /api/load, path or upload), land in a
local SQLite store (the derived cache; record files stay the
source of truth), and every panel and agent heuristic is SQL
over runs/tracks/frames/events. Load some, load more, dedupe by
run_id (record content hash), enable/disable per run, and
re-aggregate over the enabled set. Pooled aggregates group by
map + roster composition in SQL, so pooling across maps or
fields is impossible by construction.

bot_id is a deterministic UUIDv5 over a fixed namespace with
map identity (name + BSP checksum when the record carries one,
name alone otherwise) + bot name: the cross-match identity of
a bot within a map, so aggregation by bot is one GROUP BY
bot_id. Track identity stays (run_id, seat); backend and
difficulty are separate columns because the same bot_id can run
either backend at any difficulty.

SQLite because DuckDB is not installed here; SQL is the
contract and DuckDB is the candidate when frames volume
(columnar territory past ~10M rows) demands it. Schema-1
records still load with derived events (provenance='derived');
schema-2 records (host-observation widening, Ryan host-only
2026-12-25) carry full player rows plus entity event/item
change rows, and land recorded events under the same type
names: powerup spans, flag objective events, weapon fire,
hit proxy, pickup identity, attributed frag/death from
EV_OBITUARY. Exact damage amounts stay absent (guest hook,
not taken) and are never invented.

Selection/slice state is passed per call (enabled runs persist
in the DB; region/filters are parameters), so CLI, REST, and a
future MCP wrapper are all stateless over the DB cache file.
"""
import argparse, gzip, hashlib, json, math, os, re, sqlite3, threading, uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_DB = Path("match-viewer.db")
SCHEMA_VERSION = 2        # event/record schema contract version
AGGREGATION_VERSION = 3   # derived-event + summary computation version (3: PERS_CAPTURES index fix)
# Fixed namespace for bot_id UUIDv5; changing it re-identifies every bot.
BOT_NS = uuid.UUID("8f2c6a4e-3b1d-4e7a-9c5f-2d6a1b8e4f70")

def bot_id(map_name, bsp_checksum, bot_name):
    """Cross-match bot identity within a map (Ryan, issue #18)."""
    identity = f"{map_name}:{bsp_checksum or ''}\n{bot_name}"
    return str(uuid.uuid5(BOT_NS, identity))
LOCK = threading.Lock()
WEAPONS = ["none","gauntlet","machinegun","shotgun","grenade","rocket",
           "lightning","railgun","plasma","bfg","grapple",
           "nailgun","prox_launcher","chaingun"]
# PW_* (bg_public.h powerup_t); flags ride the same array.
POWERUPS = ["none","quad","battlesuit","haste","invis","regen",
            "flight","redflag","blueflag","neutralflag","scout",
            "guard","doubler","ammoregen","invulnerability"]
FLAG_PW = {7: "red", 8: "blue", 9: "neutral"}
# MOD_* (bg_public.h meansOfDeath_t order as catalogued).
MEANS = ["MOD_UNKNOWN","MOD_SHOTGUN","MOD_GAUNTLET","MOD_MACHINEGUN",
         "MOD_GRENADE","MOD_GRENADE_SPLASH","MOD_ROCKET",
         "MOD_ROCKET_SPLASH","MOD_PLASMA","MOD_PLASMA_SPLASH",
         "MOD_RAILGUN","MOD_LIGHTNING","MOD_BFG","MOD_BFG_SPLASH",
         "MOD_WATER","MOD_SLIME","MOD_LAVA","MOD_CRUSH",
         "MOD_TELEFRAG","MOD_FALLING","MOD_SUICIDE",
         "MOD_TARGET_LASER","MOD_TRIGGER_HURT","MOD_NAIL",
         "MOD_CHAINGUN","MOD_PROXIMITY_MINE","MOD_KAMIKAZE",
         "MOD_JUICED","MOD_GRAPPLE"]
# bg_itemlist index -> (classname, IT_*); modelindex on item
# entities and EV_ITEM_PICKUP eventParm carry this index
# (g_items.c). Missionpack layout, as the guest QVM builds.
ITEMS = [None,
 ("item_armor_shard","IT_ARMOR"),("item_armor_combat","IT_ARMOR"),
 ("item_armor_body","IT_ARMOR"),("item_health_small","IT_HEALTH"),
 ("item_health","IT_HEALTH"),("item_health_large","IT_HEALTH"),
 ("item_health_mega","IT_HEALTH"),("weapon_gauntlet","IT_WEAPON"),
 ("weapon_shotgun","IT_WEAPON"),("weapon_machinegun","IT_WEAPON"),
 ("weapon_grenadelauncher","IT_WEAPON"),
 ("weapon_rocketlauncher","IT_WEAPON"),("weapon_lightning","IT_WEAPON"),
 ("weapon_railgun","IT_WEAPON"),("weapon_plasmagun","IT_WEAPON"),
 ("weapon_bfg","IT_WEAPON"),("weapon_grapplinghook","IT_WEAPON"),
 ("ammo_shells","IT_AMMO"),("ammo_bullets","IT_AMMO"),
 ("ammo_grenades","IT_AMMO"),("ammo_cells","IT_AMMO"),
 ("ammo_lightning","IT_AMMO"),("ammo_rockets","IT_AMMO"),
 ("ammo_slugs","IT_AMMO"),("ammo_bfg","IT_AMMO"),
 ("holdable_teleporter","IT_HOLDABLE"),("holdable_medkit","IT_HOLDABLE"),
 ("item_quad","IT_POWERUP"),("item_enviro","IT_POWERUP"),
 ("item_haste","IT_POWERUP"),("item_invis","IT_POWERUP"),
 ("item_regen","IT_POWERUP"),("item_flight","IT_POWERUP"),
 ("team_CTF_redflag","IT_TEAM"),("team_CTF_blueflag","IT_TEAM"),
 ("holdable_kamikaze","IT_HOLDABLE"),("holdable_portal","IT_HOLDABLE"),
 ("holdable_invulnerability","IT_HOLDABLE"),("ammo_nails","IT_AMMO"),
 ("ammo_mines","IT_AMMO"),("ammo_belt","IT_AMMO"),
 ("item_scout","IT_PERSISTANT_POWERUP"),
 ("item_guard","IT_PERSISTANT_POWERUP"),
 ("item_doubler","IT_PERSISTANT_POWERUP"),
 ("item_ammoregen","IT_PERSISTANT_POWERUP"),
 ("team_CTF_neutralflag","IT_TEAM"),("item_redcube","IT_TEAM"),
 ("item_bluecube","IT_TEAM"),("weapon_nailgun","IT_WEAPON"),
 ("weapon_prox_launcher","IT_WEAPON"),("weapon_chaingun","IT_WEAPON")]
FLAG_MODELS = {34: "red", 35: "blue", 46: "neutral"}
TEAMS = {0: "free", 1: "red", 2: "blue", 3: "spectator"}
# persistant[] index (bg_public.h persEnum_t); 15 is past the enum.
PERS_CAPTURES = 14

SCHEMA = """
CREATE TABLE IF NOT EXISTS runs(
  run_id TEXT PRIMARY KEY, map TEXT, bsp_checksum TEXT, seed INT,
  ticks INT, gametype INT, schema INT, enabled INT DEFAULT 1, label TEXT);
CREATE TABLE IF NOT EXISTS tracks(
  run_id TEXT, seat INT, bot_id TEXT, name TEXT, backend TEXT, difficulty INT,
  PRIMARY KEY(run_id, seat));
CREATE INDEX IF NOT EXISTS tr_bot ON tracks(bot_id);
CREATE TABLE IF NOT EXISTS frames(
  run_id TEXT, tick INT, seat INT, bot_id TEXT, x REAL, y REAL, z REAL,
  vx REAL, vy REAL, vz REAL, yaw REAL, hp INT, armor INT, weapon INT, score INT,
  PRIMARY KEY(run_id, tick, seat));
CREATE TABLE IF NOT EXISTS events(
  run_id TEXT, tick INT, seat INT, bot_id TEXT, type TEXT, backend TEXT,
  difficulty INT, payload TEXT, provenance TEXT);
CREATE INDEX IF NOT EXISTS ev_bot ON events(bot_id, type);
CREATE INDEX IF NOT EXISTS ev_run_tick ON events(run_id, tick);
CREATE INDEX IF NOT EXISTS ev_type ON events(type);
CREATE INDEX IF NOT EXISTS fr_run_tick ON frames(run_id, tick);
"""

def db(db_path=None):
    con = sqlite3.connect(db_path or DEFAULT_DB)
    con.row_factory = sqlite3.Row
    con.executescript(SCHEMA)
    return con

def find_records(path):
    p = Path(path).expanduser()
    if p.is_file():
        return [p]
    if (p / "record.jsonl").is_file():
        return [p / "record.jsonl"]
    return sorted(p.glob("match-*/record.jsonl"))

def derive_events(meta, frames_by_seat, bot_ids, full_by_seat=None,
                  ev_rows=(), item_rows=()):
    """Derived events (provenance='derived') plus, for schema 2,
    recorded host-observation events. Positions in payload.
    Schema 2 suppresses derived death/frag/score_down: the
    EV_OBITUARY rows replace them with attribution, so summary
    counts never double."""
    roster = meta["roster"]
    out = []
    def ev(tick, seat, typ, payload):
        r = roster[seat]
        out.append((tick, seat, bot_ids[seat], typ, r["lib"], r["skill"],
                    json.dumps(payload), "derived"))
    for seat, rows in frames_by_seat.items():
        prev = None
        for row in rows:
            tick, o, v, hp, weap, score = row[0], row[1], row[2], row[4], row[6], row[7]
            pos = {"x": o[0], "y": o[1], "z": o[2]}
            if prev is None:
                ev(tick, seat, "spawn", pos)
            else:
                ptick, php, pweap, pscore = prev
                if php > 0 and hp <= 0:
                    if meta.get("schema", 1) < 2:
                        ev(tick, seat, "death", pos)
                elif php <= 0 and hp > 0:
                    ev(tick, seat, "respawn", pos)
                if meta.get("schema", 1) < 2:
                    if score > pscore:
                        ev(tick, seat, "frag", {**pos, "score": score})
                    elif score < pscore:
                        ev(tick, seat, "score_down",
                           {**pos, "score": score})
                if hp > 0 and weap != pweap:
                    ev(tick, seat, "weapon_swap",
                       {**pos, "from": WEAPONS[pweap] if pweap < len(WEAPONS) else pweap,
                        "to": WEAPONS[weap] if weap < len(WEAPONS) else weap})
            prev = (tick, hp, weap, score)
        # stall windows: 1s windows, displacement <40u and mean speed <80u/s, merged
        stall_start, stall_end, stall_pos = None, None, None
        for i in range(0, len(rows) - 20, 20):
            a, b = rows[i], rows[i + 20]
            disp = math.dist(a[1], b[1])
            speed = sum(math.sqrt(r[2][0]**2 + r[2][1]**2) for r in rows[i:i+20]) / 20
            if a[4] > 0 and disp < 40 and speed < 80:
                if stall_start is None:
                    stall_start, stall_pos = a[0], a[1]
                stall_end = b[0]
            elif stall_start is not None:
                ev(stall_start, seat, "stall",
                   {"x": stall_pos[0], "y": stall_pos[1], "z": stall_pos[2],
                    "duration_ticks": stall_end - stall_start})
                stall_start = None
        if stall_start is not None:
            ev(stall_start, seat, "stall",
               {"x": stall_pos[0], "y": stall_pos[1], "z": stall_pos[2],
                "duration_ticks": stall_end - stall_start})
    if meta.get("schema", 1) >= 2 and full_by_seat:
        out.extend(derive_v2(meta, full_by_seat, bot_ids,
                             ev_rows, item_rows))
    return out

def derive_v2(meta, full_by_seat, bot_ids, ev_rows, item_rows):
    """Schema-2 recorded events from host observation only.

    Player rows carry ammo/powerup-expiry/stats/persistant;
    ev rows carry entity EV_* changes with eventParm (means of
    death on EV_OBITUARY with other=victim, other2=killer; item
    modelindex on pickups); item rows carry ET_ITEM state.
    Provenance 'recorded' where the host fact is direct,
    'derived' for flag_return/objective pairing inference.
    Exact damage amounts are absent by design (guest hook)."""
    roster = meta["roster"]
    n = len(roster)
    out = []
    def ev(tick, seat, typ, payload, prov="recorded"):
        if seat is None:
            out.append((tick, None, None, typ, None, None,
                        json.dumps(payload), prov))
        else:
            r = roster[seat]
            out.append((tick, seat, bot_ids[seat], typ, r["lib"],
                        r["skill"], json.dumps(payload), prov))
    def pos(row):
        o = row["o"]
        return {"x": o[0], "y": o[1], "z": o[2]}
    def team_of(seat, tick=None):
        rows = full_by_seat.get(seat) or []
        if not rows:
            return None
        row = rows[-1]
        if tick is not None:
            for r in rows:
                if r["tick"] <= tick:
                    row = r
                else:
                    break
        return TEAMS.get(row["pers"][3])
    # --- powerup + flag-carry spans from the expiry array ---
    captures = []          # (tick, seat, flag_team)
    flag_clears = []       # (tick, seat, flag_team, kind)
    for seat, rows in full_by_seat.items():
        active = {}        # pw index -> (start_tick, expiry)
        prev = None
        for row in rows:
            tick = row["tick"]
            for idx, expiry in enumerate(row["pw"]):
                if idx == 0 or idx >= len(POWERUPS):
                    continue
                was = active.get(idx)
                if expiry and was is None:
                    active[idx] = (tick, expiry, pos(row))
                elif expiry and was and expiry > was[1] + 1000:
                    # refreshed (re-pickup extends): close + reopen
                    _close_span(ev, pos, seat, idx, was, tick, row,
                                "refreshed", flag_clears)
                    active[idx] = (tick, expiry, pos(row))
                elif not expiry and was:
                    reason = "death" if row["hp"] <= 0 else "expired"
                    _close_span(ev, pos, seat, idx, was, tick, row,
                                reason, flag_clears)
                    del active[idx]
            # capture: PERS_CAPTURES increments while carrying
            if prev is not None and \
                    row["pers"][PERS_CAPTURES] > prev["pers"][PERS_CAPTURES]:
                carried = [FLAG_PW[i] for i in active if i in FLAG_PW]
                flag_team = carried[0] if carried else None
                captures.append((tick, seat, flag_team))
                ev(tick, seat, "flag_capture",
                   {**pos(row), "flag_team": flag_team,
                    "team": team_of(seat, tick),
                    "captures_after": row["pers"][PERS_CAPTURES]})
                ev(tick, seat, "objective_complete",
                   {**pos(row), "objective": "flag_capture",
                    "flag_team": flag_team,
                    "team": team_of(seat, tick)}, prov="derived")
            # score_change with reason from same-tick facts
            if prev is not None and row["score"] != prev["score"]:
                ev(tick, seat, "score_change",
                   {"delta": row["score"] - prev["score"],
                    "score_after": row["score"]}, prov="derived")
            prev = row
        last = rows[-1] if rows else None
        for idx, was in list(active.items()):
            if last:
                _close_span(ev, pos, seat, idx, was, last["tick"],
                            last, "match_end", flag_clears)
    # flag_drop: carry cleared without capture at that tick
    capture_keys = {(t, s) for t, s, _ in captures}
    for tick, seat, flag_team, reason in flag_clears:
        if (tick, seat) in capture_keys or reason == "match_end":
            continue
        rows = full_by_seat.get(seat) or []
        row = next((r for r in rows if r["tick"] >= tick),
                   rows[-1] if rows else {"o": [0, 0, 0]})
        ev(tick, seat, "flag_drop",
           {**pos(row), "flag_team": flag_team,
            "reason": "death" if reason == "death" else "voluntary"},
           prov="derived")
    # flag_return: base flag item leaves EF_NODRAW (128) with no
    # capture of that flag within +-2 ticks. Returner is not
    # host-visible; by_seat stays null rather than guessed.
    base_state = {}
    for r in item_rows:
        model = r["model"]
        if model not in FLAG_MODELS or r["model2"]:
            continue
        nodraw = bool(r["ef"] & 128)
        was = base_state.get(r["id"])
        if was and not nodraw:
            flag_team = FLAG_MODELS[model]
            if not any(abs(t - r["tick"]) <= 2 and ft == flag_team
                       for t, _, ft in captures):
                o = r["o"]
                ev(r["tick"], None, "flag_return",
                   {"x": o[0], "y": o[1], "z": o[2],
                    "flag_team": flag_team, "by_seat": None},
                   prov="derived")
        base_state[r["id"]] = nodraw
    # --- entity events: fire / hit / pickup / obituary ---
    seen_pickup = set()
    for r in ev_rows:
        tick, code = r["tick"], r["ev"]
        o = r["o"]
        p = {"x": o[0], "y": o[1], "z": o[2]}
        seat = r["client"] if 0 <= r["client"] < n else (
            r["id"] if 0 <= r["id"] < n else None)
        weapon = (WEAPONS[r["weap"]] if 0 <= r["weap"] < len(WEAPONS)
                  else str(r["weap"]))
        if code == 23 and seat is not None:      # EV_FIRE_WEAPON
            rows = full_by_seat.get(seat) or []
            row = next((x for x in rows if x["tick"] == tick), None)
            payload = {**p, "weapon": weapon, "weapon_id": r["weap"]}
            if row:
                payload["dir"] = [row["a"][1], row["a"][0]]
            ev(tick, seat, "weapon_fire", payload)
        elif code in (48, 49, 50, 51, 52, 53, 54):
            # hit proxy: flesh/wall/missile/rail/shotgun impacts.
            # Shooter is other (bullet) or owner (missile);
            # victim is parm (bullet flesh) or other (missile).
            shooter = r["other"] if code in (48, 49, 53, 54) \
                else r["owner"]
            if not (0 <= shooter < n):
                shooter = seat
            if shooter is None or not (0 <= shooter < n):
                continue
            victim = r["parm"] if code == 48 else (
                r["other"] if code == 50 else None)
            surface = {48: "flesh", 49: "wall", 50: "missile",
                       51: "missile_miss", 52: "metal",
                       53: "rail", 54: "shotgun"}[code]
            ev(tick, shooter, "hit",
               {**p, "surface": surface, "weapon": weapon,
                "weapon_id": r["weap"],
                "victim_seat": victim if victim is not None
                and 0 <= victim < n else None,
                "proxy": True})
        elif code in (19, 20) and seat is not None:
            # EV_ITEM_PICKUP / GLOBAL: parm is bg_itemlist index.
            # Global duplicates the normal event for powerups.
            key = (tick, seat, r["parm"])
            if key in seen_pickup:
                continue
            seen_pickup.add(key)
            item = ITEMS[r["parm"]] if 0 <= r["parm"] < len(ITEMS) \
                else None
            ev(tick, seat, "pickup",
               {**p, "item": item[0] if item else f"item_{r['parm']}",
                "item_type": item[1] if item else None,
                "item_index": r["parm"]})
        elif code == 60:                          # EV_OBITUARY
            victim, killer = r["other"], r["other2"]
            means = (MEANS[r["parm"]] if 0 <= r["parm"] < len(MEANS)
                     else f"MOD_{r['parm']}")
            if 0 <= victim < n:
                ev(tick, victim, "death",
                   {**p, "means": means,
                    "attacker_seat": killer if 0 <= killer < n
                    else None,
                    "attacker_backend": roster[killer]["lib"]
                    if 0 <= killer < n else None})
            if 0 <= killer < n and 0 <= victim < n:
                if killer == victim:
                    ev(tick, killer, "suicide",
                       {**p, "means": means})
                elif team_of(killer, tick) not in (None, "free") \
                        and team_of(killer, tick) == team_of(victim, tick):
                    ev(tick, killer, "teamkill",
                       {**p, "means": means, "victim_seat": victim,
                        "victim_backend": roster[victim]["lib"],
                        "team": team_of(killer, tick)})
                else:
                    ev(tick, killer, "frag",
                       {**p, "means": means, "victim_seat": victim,
                        "victim_backend": roster[victim]["lib"]})
            elif 0 <= victim < n:
                ev(tick, victim, "suicide",
                   {**p, "means": means, "world": True})
        elif code == 14 and seat is not None:     # EV_JUMP
            ev(tick, seat, "jump", p)
        elif code == 13 and seat is not None:     # EV_JUMP_PAD
            ev(tick, seat, "jumppad", p)
        elif code in (42, 43) and seat is not None:
            ev(tick, seat, "teleport",
               {**p, "phase": "in" if code == 42 else "out"})
    return out


def _close_span(ev, pos, seat, idx, was, tick, row, reason,
                flag_clears):
    start, expiry, start_pos = was
    if idx in FLAG_PW:
        ev(start, seat, "flag_pickup",
           {**start_pos, "flag_team": FLAG_PW[idx],
            "duration_ticks": tick - start})
        flag_clears.append((tick, seat, FLAG_PW[idx], reason))
    else:
        ev(start, seat, "powerup_start",
           {**start_pos, "powerup": POWERUPS[idx],
            "powerup_id": idx, "expires_ms": expiry,
            "duration_ticks": tick - start})
        ev(tick, seat, "powerup_end",
           {"powerup": POWERUPS[idx], "powerup_id": idx,
            "reason": reason})


def load_record(con, text, label):
    run_id = hashlib.sha256(text.encode()).hexdigest()[:16]
    if con.execute("SELECT 1 FROM runs WHERE run_id=?", (run_id,)).fetchone():
        return run_id, False
    meta, frames, by_seat = None, [], {}
    raw_frames = []
    full_by_seat, ev_rows, item_rows = {}, [], []
    for line in text.splitlines():
        if not line.strip():
            continue
        r = json.loads(line)
        if r["t"] == "meta":
            meta = r
        elif r["t"] == "bot":
            raw_frames.append((r["tick"], r["c"], *r["o"], *r["v"],
                               r["a"][1], r["hp"], r["armor"], r["weap"],
                               r["score"]))
            by_seat.setdefault(r["c"], []).append(
                (r["tick"], r["o"], r["v"], r["a"], r["hp"], r["armor"],
                 r["weap"], r["score"]))
            if "pw" in r:
                full_by_seat.setdefault(r["c"], []).append(r)
        elif r["t"] == "ev":
            ev_rows.append(r)
        elif r["t"] == "item":
            item_rows.append(r)
    if meta is None:
        raise ValueError("record has no meta line")
    if meta.get("schema") not in (1, 2):
        raise ValueError(f"unsupported record schema {meta.get('schema')}")
    bot_ids = [bot_id(meta["map"], meta.get("bsp_checksum"), r["name"])
               for r in meta["roster"]]
    frames = [(run_id, tick, seat, bot_ids[seat], *rest)
              for tick, seat, *rest in raw_frames]
    con.execute("INSERT INTO runs VALUES (?,?,?,?,?,?,?,?,?)",
                (run_id, meta["map"], meta.get("bsp_checksum"), meta["seed"],
                 meta["ticks"], meta.get("gametype", 0), meta["schema"], 1, label))
    con.executemany("INSERT INTO tracks VALUES (?,?,?,?,?,?)",
                    [(run_id, i, bot_ids[i], r["name"], r["lib"], r["skill"])
                     for i, r in enumerate(meta["roster"])])
    con.executemany(
        "INSERT INTO frames VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)", frames)
    con.executemany("INSERT INTO events VALUES (?,?,?,?,?,?,?,?,?)",
                    [(run_id, *e)
                     for e in derive_events(meta, by_seat, bot_ids, full_by_seat,
                               ev_rows, item_rows)])
    return run_id, True

def load_path(path, db_path=None):
    records = find_records(path)
    if not records:
        raise ValueError(f"no records found at {path}")
    loaded, skipped = [], []
    with LOCK, db(db_path) as con:
        for rec in records:
            label = f"{rec.parent.parent.name}/{rec.parent.name}"
            run_id, fresh = load_record(con, rec.read_text(), label)
            (loaded if fresh else skipped).append(run_id)
        con.commit()
    return {"loaded": loaded, "already_present": skipped,
            "warnings": map_warnings(db_path)}

def load_text(text, label="upload", db_path=None):
    with LOCK, db(db_path) as con:
        run_id, fresh = load_record(con, text, label)
        con.commit()
    return {"loaded": [run_id] if fresh else [],
            "already_present": [] if fresh else [run_id],
            "warnings": map_warnings(db_path)}


def _upload_label(rel_path):
    """Label from a directory-picker relative path, mirroring
    load_path: sweep/match-0000/record.jsonl -> sweep/match-0000."""
    parts = [p for p in str(rel_path).replace("\\", "/").split("/")
             if p not in ("", ".", "..")]
    if parts and parts[-1] == "record.jsonl":
        parts = parts[:-1]
    return "/".join(parts[-2:]) if parts else "upload"


def load_uploads(files, db_path=None):
    """Directory-picker upload: [{path, text}, ...] from the OS
    file explorer (webkitdirectory). Only record.jsonl files load;
    other files in the picked tree (summary.json, stderr.log,
    pack/) are ignored and counted. Dedupe/load-more as load_path."""
    records = [f for f in files
               if str(f.get("path", "")).replace("\\", "/")
               .endswith("record.jsonl")]
    if not records:
        raise ValueError("no record.jsonl files in picked directory")
    loaded, skipped = [], []
    with LOCK, db(db_path) as con:
        for f in sorted(records, key=lambda f: f["path"]):
            run_id, fresh = load_record(
                con, f["text"], _upload_label(f["path"]))
            (loaded if fresh else skipped).append(run_id)
        con.commit()
    return {"loaded": loaded, "already_present": skipped,
            "ignored_files": len(files) - len(records),
            "warnings": map_warnings(db_path)}


def browse(rel=".", root=None):
    """In-app directory browser for the load-path input, rooted at
    the server working directory. Relative load paths resolve
    against that same cwd. Escape above the root is refused."""
    root = Path(root or os.getcwd()).resolve()
    target = (root / rel).resolve()
    if target != root and root not in target.parents:
        raise ValueError("browse path escapes server working directory")
    if not target.is_dir():
        raise ValueError(f"not a directory: {rel}")
    entries = []
    for child in sorted(target.iterdir(),
                        key=lambda c: (not c.is_dir(), c.name)):
        if child.name.startswith("."):
            continue
        entry = {"name": child.name, "dir": child.is_dir(),
                 "path": str(child.relative_to(root))}
        if child.is_dir():
            entry["records"] = len(find_records(child))
        entries.append(entry)
    return {"cwd": str(root),
            "path": str(target.relative_to(root)) if target != root else ".",
            "parent": (str(target.parent.relative_to(root))
                       if target != root else None),
            "records_here": len(find_records(target)),
            "entries": entries}


def map_warnings(db_path=None):
    with db(db_path) as con:
        rows = con.execute(
            "SELECT map, group_concat(DISTINCT bsp_checksum) FROM runs "
            "GROUP BY map").fetchall()
    out = []
    for m, checks in rows:
        distinct = sorted(c for c in (checks or "").split(",") if c)
        if len(distinct) > 1:
            out.append(f"map {m} loaded with multiple BSP checksums "
                       f"{distinct}; runs group by map identity, "
                       f"geometry may not match all of them")
    return out


def query(sql, params=(), db_path=None):
    with db(db_path) as con:
        cur = con.execute(sql, params)
        cols = [d[0] for d in cur.description] if cur.description else []
        return cols, [list(r) for r in cur.fetchall()]




def runs(db_path=None):
    cols, rows = query(
        "SELECT r.*, (SELECT count(*) FROM events e WHERE e.run_id=r.run_id) "
        "events FROM runs r ORDER BY r.map, r.seed", db_path=db_path)
    return {"columns": cols, "rows": rows,
            "schema_version": SCHEMA_VERSION,
            "aggregation_version": AGGREGATION_VERSION}


def set_enabled(run_id, enabled, db_path=None):
    with LOCK, db(db_path) as con:
        cur = con.execute("UPDATE runs SET enabled=? WHERE run_id=?",
                          (1 if enabled else 0, run_id))
        con.commit()
        if cur.rowcount == 0:
            raise ValueError(f"unknown run_id {run_id}")
    return {"run_id": run_id, "enabled": bool(enabled)}


def summary(t0=0, t1=10**9, mode="match", db_path=None):
    """Summary slice. By match by default (field composition is
    context: a difficulty-2 bot vs all 5s is a different
    measurement than vs other 2s); pooled groups by map + field
    + backend + difficulty in SQL, so pooling across maps or
    roster compositions is impossible by construction."""
    roster_join = """
      JOIN (SELECT run_id, group_concat(difficulty, ',') field,
              sum(difficulty) field_sum, count(*) field_n
            FROM (SELECT run_id, difficulty FROM tracks
                  ORDER BY run_id, difficulty)
            GROUP BY run_id) ro ON ro.run_id=r.run_id"""
    metrics = """
        sum(e.type='frag') frags, sum(e.type='death') deaths,
        sum(e.type='weapon_swap') weapon_swaps,
        sum(e.type='stall') stalls,
        round(sum(CASE WHEN e.type='stall'
          THEN json_extract(e.payload,'$.duration_ticks') ELSE 0 END)/20.0,1)
          stall_s,
        sum(e.type='powerup_start') powerups,
        sum(e.type='weapon_fire') fires, sum(e.type='hit') hits,
        sum(e.type='pickup') pickups,
        sum(e.type='flag_pickup') flag_pickups,
        sum(e.type='flag_capture') captures"""
    opp = ("round((ro.field_sum - e.difficulty) * 1.0 "
           "/ (ro.field_n - 1), 2) opp_mean")
    if mode == "pooled":
        cols, rows = query(f"""
          SELECT r.map, ro.field, e.backend, e.difficulty,
            count(DISTINCT e.run_id) matches, {opp}, {metrics}
          FROM events e JOIN runs r ON r.run_id=e.run_id {roster_join}
          WHERE r.enabled=1 AND e.seat IS NOT NULL AND e.tick BETWEEN ? AND ?
          GROUP BY r.map, ro.field, e.backend, e.difficulty
          ORDER BY r.map, ro.field, e.backend, e.difficulty""",
          (t0, t1), db_path)
    elif mode == "match":
        cols, rows = query(f"""
          SELECT r.label "match", r.seed, r.map, ro.field,
            e.backend, e.difficulty, count(DISTINCT e.seat) bots,
            {opp}, {metrics}
          FROM events e JOIN runs r ON r.run_id=e.run_id {roster_join}
          WHERE r.enabled=1 AND e.seat IS NOT NULL AND e.tick BETWEEN ? AND ?
          GROUP BY r.run_id, e.backend, e.difficulty
          ORDER BY r.map, r.seed, e.backend, e.difficulty""",
          (t0, t1), db_path)
    else:
        raise ValueError(f"unknown summary mode {mode!r}")
    return {"columns": cols, "rows": rows, "t0": t0, "t1": t1,
            "mode": mode, "schema_version": SCHEMA_VERSION,
            "aggregation_version": AGGREGATION_VERSION}


def events_slice(t0=0, t1=10**9, run="", search="", etype="",
                 limit=800, db_path=None):
    where = """FROM events e JOIN runs r ON r.run_id=e.run_id
      LEFT JOIN tracks t ON t.run_id=e.run_id AND t.seat=e.seat
      WHERE r.enabled=1 AND e.tick BETWEEN ? AND ?
        AND (?='' OR e.run_id=?) AND (?='' OR e.type=?)
        AND (?='' OR e.type LIKE ? OR t.name LIKE ? OR e.payload LIKE ?)"""
    params = (t0, t1, run, run, etype, etype,
              search, f"%{search}%", f"%{search}%", f"%{search}%")
    cols, rows = query(f"""
      SELECT e.tick, r.label run, r.seed, e.seat, t.name bot,
             e.type, e.backend, e.difficulty, e.payload, e.bot_id
      {where} ORDER BY e.tick, r.seed, e.seat LIMIT ?""",
      params + (limit,), db_path)
    _, total = query(f"SELECT count(*) {where}", params, db_path)
    _, types = query("""
      SELECT e.type, count(*) FROM events e
      JOIN runs r ON r.run_id=e.run_id WHERE r.enabled=1
      GROUP BY e.type ORDER BY e.type""", db_path=db_path)
    return {"columns": cols, "rows": rows, "total": total[0][0],
            "types": types}


def markers(t0=0, t1=10**9, db_path=None):
    cols, rows = query("""
      SELECT e.type, json_extract(e.payload,'$.x'),
             json_extract(e.payload,'$.y'), e.tick, t.name
      FROM events e JOIN runs r ON r.run_id=e.run_id
      LEFT LEFT JOIN tracks t ON t.run_id=e.run_id AND t.seat=e.seat
      WHERE r.enabled=1 AND e.tick BETWEEN ? AND ?
        AND e.type IN ('frag','spawn','respawn','stall','death',
          'powerup_start','flag_pickup','flag_capture','flag_drop',
          'flag_return','objective_complete','pickup')
        AND json_extract(e.payload,'$.x') IS NOT NULL""",
      (t0, t1), db_path)
    return {"columns": cols, "rows": rows}


def positions(run, tick, db_path=None):
    cols, rows = query("""
      SELECT f.seat, t.name, t.backend, t.difficulty, f.x, f.y, f.z,
             f.yaw, f.hp, f.armor, f.weapon, f.score, f.bot_id
      FROM frames f JOIN tracks t
        ON t.run_id=f.run_id AND t.seat=f.seat
      WHERE f.run_id=? AND f.tick=? ORDER BY f.seat""",
      (run, tick), db_path)
    return {"columns": cols, "rows": rows}


def tracks(run, db_path=None):
    _, tr = query("SELECT seat,name,backend,difficulty,bot_id FROM tracks "
                  "WHERE run_id=? ORDER BY seat", (run,), db_path)
    _, evs = query("SELECT seat,tick,type FROM events WHERE run_id=? "
                   "ORDER BY tick", (run,), db_path)
    _, hp = query("SELECT seat,tick,hp FROM frames WHERE run_id=? "
                  "AND tick%10=0 ORDER BY seat,tick", (run,), db_path)
    return {"tracks": tr, "events": evs, "hp": hp}


READONLY = re.compile(r"^\s*(select|with)\b", re.I)
FORBIDDEN = re.compile(r"\b(insert|update|delete|drop|alter|create|replace|"
                       r"attach|pragma|vacuum|reindex)\b", re.I)


def query_sql(sql, db_path=None, limit=2000):
    """Read-only SQL over runs/tracks/frames/events: the agent
    heuristic surface, identical via CLI, REST, and UI SQL tab."""
    sql = sql.strip().rstrip(";")
    if not READONLY.match(sql) or FORBIDDEN.search(sql) or ";" in sql:
        raise ValueError("read-only SELECT/WITH only")
    cols, rows = query(sql, db_path=db_path)
    return {"columns": cols, "rows": rows[:limit],
            "truncated": len(rows) > limit}
