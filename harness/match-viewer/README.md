# Match viewer (botlib campaign M1)

The consumer half of the headless match tooling. The runner
(`harness/match-runner/`, see its README for the record
contract) is the producer: it runs matches and saves
per-match JSONL records plus a sweep index. This viewer
loads one or more of those runs, toggles and compares run
to run, and aggregates across runs. It never runs a match,
and the runner never grows viewer logic — the record files
are the whole interface, and they are the source of truth
(no database; any index is derived on load).

![Replay: one run mid-match on the top-down AAS map, timeline below, aggregate panel right](../../docs/images/match-viewer-replay.jpg)

![Compare: two runs side by side, synced by tick](../../docs/images/match-viewer-compare.jpg)

![Aggregate panel across a six-match sweep](../../docs/images/match-viewer-aggregate.jpg)

## Usage

```sh
# Enumerate runs from a sweep directory (or match dir, or record.jsonl)
python3 harness/match-viewer/viewer.py list harness/out/match-runner/<sweep>

# Headless aggregates (same numbers the page shows); --json for machines
python3 harness/match-viewer/viewer.py aggregate harness/out/match-runner/<sweep>
python3 harness/match-viewer/viewer.py aggregate <sweep> <match-dir> --json

# Self-contained viewer page (index.html + data.json; opens as a local file)
python3 harness/match-viewer/viewer.py build harness/out/match-runner/<sweep> \
  --out harness/out/match-viewer/sweep
```

Several paths load several runs; duplicates load once.
Sweep matches the index marks failed are skipped and named
on stderr. Unknown schema versions, corrupt lines, and
records named by a sweep index but missing on disk fail
loudly with exit code 2. `build` needs per-tick rows, so a
`--record none` record is rejected there (it still
aggregates). The AAS map backdrop comes from the harness
pack (`--pack`, default `dist/baseoa/harness.pk3`); without
it the map draws from bot positions alone.

The page: run picker toggles run A; a compare run overlays
as ghost wedges on the same map or sits side by side, both
synced by tick; timeline scrub/play/step with event
markers; per-bot table at the current tick; aggregate panel
over checkbox-selected runs with frag share and confidence
interval split by lib; per-bot distributions across all
loaded runs; position heat map over the selected runs;
event list with type filter, click to jump. Circle markers
are lib `c`, square outlines lib `rust`, ready for M3
mixed-lib records. URL parameters (`?run=0&compare=1&
mode=side&tick=600&heat=1`) open a specific state.

## Aggregation definitions

`aggregate.py` is the one computation behind both front
ends: the CLI prints it, the page embeds it (subset
selection in the page re-sums the module's per-run outputs
with the same Wilson formula). Per run and across runs it
computes score and deaths per bot and per lib slot (roster
`lib` field; all-`c` today, already split for M3), frag
share and deaths share per lib with a 95% Wilson interval,
per-bot score/deaths/path/time-to-first-frag/stuck
distributions across runs, weapon-holding time, health and
armor distributions, and a per-map position heat map
(96-unit cells, alive ticks only).

## Honesty limits (record schema 1)

- Score is frags net of suicides, not a pure frag count.
  There is no frag attribution, means of death, damage,
  shot accuracy, or pickup event in the record, and the
  viewer does not invent them. Deaths come from the
  summary line; death/respawn events in the list are
  inferred from health crossing zero and labeled inferred.
- Weapon time is time holding a weapon, not firing it.
- The stuck proxy is low displacement (<40 units) at low
  mean speed (<80 u/s) over 1 s windows; a bot deliberately
  holding a position looks the same.
- The frag-share interval treats frags as independent.
  Frags inside one match are correlated, so the true
  interval is wider. With a single lib there is no contrast
  and the interval is reported as such, never as a Wilson
  interval around 100%.

## What M1d builds on this

M1d statistics extend `aggregate.py`, not the page: the
C-vs-C null calibration (slot-label A/B on all-C sweeps),
the within-match design effect that replaces the naive
Wilson interval, match-count sizing from measured variance,
and the broken-bot detection negative test. The CLI
`aggregate --json` output is the scriptable surface those
checks consume; the viewer stays a rendering of the same
numbers.

## Tests

```sh
python3 -m unittest discover harness/match-viewer/tests -v
```

Plain tool test suite rather than a harness check: this
tool gates no product behavior and its inputs are synthetic
records, so the check-spec machinery (crates, expiry,
`--negative-test`) does not apply. Negative cases are tests:
unknown schema, corrupt line, missing record, and bad CLI
input all fail loudly. A synthetic mixed-lib record proves
the lib-split aggregation and interval before M3 produces
real `rust` slots.
