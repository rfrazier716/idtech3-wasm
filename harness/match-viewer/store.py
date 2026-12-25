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
(columnar territory past ~10M rows) demands it. Derived
schema-1 events carry provenance='derived'; record v2 events
will land recorded under the same type names (event catalog in
issue #18). No invented data: powerups/fire/attribution are
absent from schema 1 and labeled as such in the UI.

Selection/slice state is passed per call (enabled runs persist
in the DB; region/filters are parameters), so CLI, REST, and a
future MCP wrapper are all stateless over the DB cache file.
"""
import argparse, gzip, hashlib, json, math, os, re, sqlite3, threading, uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
DEFAULT_DB = Path("match-viewer.db")
SCHEMA_VERSION = 1        # event/record schema contract version
AGGREGATION_VERSION = 1   # derived-event + summary computation version
# Fixed namespace for bot_id UUIDv5; changing it re-identifies every bot.
BOT_NS = uuid.UUID("8f2c6a4e-3b1d-4e7a-9c5f-2d6a1b8e4f70")

def bot_id(map_name, bsp_checksum, bot_name):
    """Cross-match bot identity within a map (Ryan, issue #18)."""
    identity = f"{map_name}:{bsp_checksum or ''}\n{bot_name}"
    return str(uuid.uuid5(BOT_NS, identity))
LOCK = threading.Lock()
WEAPONS = ["none","gauntlet","machinegun","shotgun","grenade","rocket",
           "lightning","railgun","plasma","bfg","grapple"]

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

def derive_events(meta, frames_by_seat, bot_ids):
    """Schema-1 derived events, provenance='derived'. Positions in payload."""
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
                    ev(tick, seat, "death", pos)
                elif php <= 0 and hp > 0:
                    ev(tick, seat, "respawn", pos)
                if score > pscore:
                    ev(tick, seat, "frag", {**pos, "score": score})
                elif score < pscore:
                    ev(tick, seat, "score_down", {**pos, "score": score})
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
    return out

def load_record(con, text, label):
    run_id = hashlib.sha256(text.encode()).hexdigest()[:16]
    if con.execute("SELECT 1 FROM runs WHERE run_id=?", (run_id,)).fetchone():
        return run_id, False
    meta, frames, by_seat = None, [], {}
    raw_frames = []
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
    if meta is None:
        raise ValueError("record has no meta line")
    if meta.get("schema") != 1:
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
                     for e in derive_events(meta, by_seat, bot_ids)])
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
        sum(e.type='powerup') powerups"""
    opp = ("round((ro.field_sum - e.difficulty) * 1.0 "
           "/ (ro.field_n - 1), 2) opp_mean")
    if mode == "pooled":
        cols, rows = query(f"""
          SELECT r.map, ro.field, e.backend, e.difficulty,
            count(DISTINCT e.run_id) matches, {opp}, {metrics}
          FROM events e JOIN runs r ON r.run_id=e.run_id {roster_join}
          WHERE r.enabled=1 AND e.tick BETWEEN ? AND ?
          GROUP BY r.map, ro.field, e.backend, e.difficulty
          ORDER BY r.map, ro.field, e.backend, e.difficulty""",
          (t0, t1), db_path)
    elif mode == "match":
        cols, rows = query(f"""
          SELECT r.label "match", r.seed, r.map, ro.field,
            e.backend, e.difficulty, count(DISTINCT e.seat) bots,
            {opp}, {metrics}
          FROM events e JOIN runs r ON r.run_id=e.run_id {roster_join}
          WHERE r.enabled=1 AND e.tick BETWEEN ? AND ?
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
      JOIN tracks t ON t.run_id=e.run_id AND t.seat=e.seat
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
      JOIN tracks t ON t.run_id=e.run_id AND t.seat=e.seat
      WHERE r.enabled=1 AND e.tick BETWEEN ? AND ?
        AND e.type IN ('frag','spawn','respawn','stall','death')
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
