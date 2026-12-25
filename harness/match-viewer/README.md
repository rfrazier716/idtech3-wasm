# Match viewer (botlib campaign M1, issue #18)

Perfetto-style consumer for headless match records: matches are
traces, bots are tracks, every panel is a SQL slice. The runner
(`harness/match-runner/`) produces per-match JSONL records; this
viewer loads one or more runs, aggregates, and presents. It
never runs a match, and the deployment contains no match data:
matches load at runtime from the site or API, load some, load
more, dedupe by `run_id` (record content hash), enable/disable
per run, re-aggregate over the enabled set.

![Main view: BSP map, summary by match, scrubber, swimlanes](../../docs/images/match-viewer-main.jpg)

![Events table](../../docs/images/match-viewer-events.jpg)

![SQL tab](../../docs/images/match-viewer-sql.jpg)

## How to run

```sh
# Build the runner and produce a sweep (see match-runner README),
# or use any existing sweep/match/record path.
python3 harness/match-viewer/viewer.py serve --port 8765
# open http://localhost:8765, load a sweep path or record file
```

## Layered backend (agent use first)

`store.py` is the core library: load/query/summary functions, no
HTTP, no session state. Selection/slice (region, filters,
summary mode) is passed per call; enabled runs persist in the
SQLite DB cache file, records on disk stay the source of truth.
The CLI wraps the core for shell agents, `server.py` wraps it as
REST + presentation, and a future MCP wrapper would be equally
thin over the same functions. SQL is the contract; SQLite today
(DuckDB not installed here), DuckDB the candidate when frames
volume reaches columnar territory.

### CLI examples (no server needed, JSON stdout, exit 0/2)

```sh
DB=/tmp/mv.db
python3 harness/match-viewer/viewer.py load \
  harness/out/match-runner/<sweep> --db $DB
python3 harness/match-viewer/viewer.py runs --db $DB
python3 harness/match-viewer/viewer.py summary --db $DB
python3 harness/match-viewer/viewer.py summary --mode pooled --db $DB

# Frag share by backend/difficulty/map
python3 harness/match-viewer/viewer.py query --db $DB \
 "SELECT r.map, e.backend, e.difficulty, count(*) frags,
   round(100.0*count(*)/sum(count(*)) OVER (PARTITION BY r.map),1) pct
  FROM events e JOIN runs r ON r.run_id=e.run_id
  WHERE r.enabled=1 AND e.type='frag'
  GROUP BY r.map, e.backend, e.difficulty ORDER BY frags DESC"

# Aggregate by bot_id (cross-match bot identity within a map)
python3 harness/match-viewer/viewer.py query --db $DB \
 "SELECT e.bot_id, t.name, count(DISTINCT e.run_id) matches,
   sum(e.type='frag') frags, sum(e.type='death') deaths
  FROM events e JOIN tracks t ON t.run_id=e.run_id AND t.seat=e.seat
  GROUP BY e.bot_id ORDER BY frags DESC"

# Stall clusters (wall-stall hotspots)
python3 harness/match-viewer/viewer.py query --db $DB \
 "SELECT round(json_extract(payload,'\$.x')/128)*128 cell_x,
   round(json_extract(payload,'\$.y')/128)*128 cell_y,
   count(*) stalls,
   sum(json_extract(payload,'\$.duration_ticks'))/20.0 stall_s
  FROM events WHERE type='stall' GROUP BY cell_x, cell_y
  ORDER BY stall_s DESC LIMIT 12"
```

### REST examples (same core, same numbers)

```sh
python3 harness/match-viewer/viewer.py serve --port 8765 --db /tmp/mv.db &
curl -s -X POST localhost:8765/api/load -H 'Content-Type: application/json' \
  -d '{"path":"harness/out/match-runner/<sweep>"}'
curl -s 'localhost:8765/api/summary?mode=match&t0=0&t1=1200'
curl -s -X POST localhost:8765/api/query -H 'Content-Type: application/json' \
  -d '{"sql":"SELECT type, count(*) n FROM events GROUP BY type"}'
curl -s localhost:8765/api/runs
curl -s -X POST localhost:8765/api/runs/<run_id>/enabled \
  -H 'Content-Type: application/json' -d '{"enabled":false}'
```

Endpoints: `POST /api/load` (path or uploaded record text),
`POST /api/query` (read-only SELECT/WITH, writes rejected),
`GET /api/runs`, `POST /api/runs/:id/enabled`,
`GET /api/summary|events|markers|positions|tracks`,
`GET /api/map/<name>` (prebaked BSP geometry, gzipped).

## Schema and guards

Tables `runs`, `tracks`, `frames`, `events`, all keyed by
`run_id`; track identity is `(run_id, seat)`. `bot_id` is a
deterministic UUIDv5 over map identity (name + BSP checksum
when known) + bot name, on tracks and denormalized onto
frames/events, so bot aggregation is one `GROUP BY bot_id`.
Backend/difficulty are separate columns. Event envelope,
per-type payload schemas, provenance, enums, and versioning
(`schema_version`, `aggregation_version`):
`docs/match-viewer-event-schema.md`.

Summary breaks down by match with roster field composition and
mean opponent difficulty (a difficulty-2 bot vs all 5s is a
different measurement than vs other 2s). Pooled mode groups by
map + field + backend + difficulty in SQL, so pooling across
maps or roster compositions is impossible by construction.
Same map name with multiple BSP checksums loads with a warning.

Derived schema-1 events (spawn/respawn/death/frag/score_down/
weapon_swap/stall) carry `provenance='derived'` and positions
in payload. No invented data: powerups, weapon fire, frag
attribution, and damage are absent from schema 1 and labeled
as such in the UI; record v2 types are reserved in the schema
doc. Stall is a displacement/speed proxy; holding a position
looks the same.

## Map geometry

Prebaked top-down BSP floors/walls for aggressor (56KB),
oa_ctf2 (88KB), oa_shouse (340KB) in `maps/`, generated by
`gen_map.py` from the harness pack BSPs
(`python3 harness/match-viewer/gen_map.py <map.bsp> maps/<map>.json`).
Z-band selector slices floors for stacked levels. Unknown maps
draw positions/markers without geometry and say so via 404.

## Tests

```sh
python3 -m unittest discover harness/match-viewer/tests -v
```
