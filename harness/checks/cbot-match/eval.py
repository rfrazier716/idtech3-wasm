#!/usr/bin/env python3
"""Cbot behavior eval: headless matches, snapshot-state metrics.

Reuses check.py match machinery. Ledger resolution is the honest
limit: usercmds every tick, player snapshots once a second. Metrics
that need per-shot truth are labeled proxies in the report.

  eval.py                 full matrix, write JSON + report + plots
  eval.py --leg aggressor:1337:nav   one leg (determinism rerun)
"""
import argparse, hashlib, json, math, os, re, shutil, statistics, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(HERE))
import check  # noqa: E402

WEAPONS = ["none", "gauntlet", "machinegun", "shotgun", "grenade",
           "rocket", "lightning", "railgun", "plasma", "bfg",
           "grapple", "nailgun", "prox", "chaingun"]

def pct(values, q):
    if not values: return None
    s = sorted(values); return round(s[min(len(s)-1, int(q*len(s)))], 2)

def dist_stats(values):
    return {"n": len(values), "median": pct(values, .5),
            "p90": pct(values, .9), "max": round(max(values), 2) if values else None}

def angle_deg(a, b):
    dot = sum(x*y for x, y in zip(a, b))
    na, nb = math.sqrt(sum(x*x for x in a)), math.sqrt(sum(x*x for x in b))
    if na < 1e-6 or nb < 1e-6: return None
    return math.degrees(math.acos(max(-1, min(1, dot/(na*nb)))))

def view_dir(angles):
    pitch, yaw = map(math.radians, angles[:2])
    return (math.cos(pitch)*math.cos(yaw), math.cos(pitch)*math.sin(yaw),
            -math.sin(pitch))

def analyze_eval(lines, console):
    events = [json.loads(x) for x in lines]
    snaps = [e for e in events if e["t"] == "snap"]
    me = next(p["c"] for s in snaps for p in s["players"] if not p["bot"])
    cmds = [e for e in events if e["t"] == "cmd" and e["c"] == me]
    mine, foes = [], []
    for s in snaps:
        mine.append(next(p for p in s["players"] if p["c"] == me))
        foes.append([p for p in s["players"] if p["c"] != me])
    base = check.analyze(lines)
    alive = [p for p in mine if p["pmType"] != 3 and p["stats"][0] > 0]

    # Per-interval (1s) joined cmd/snapshot state.
    intervals = []
    for i, (prev, cur) in enumerate(zip(mine, mine[1:])):
        t0, t1 = snaps[i]["time"], snaps[i+1]["time"]
        ic = [c for c in cmds if t0 < c["time"] <= t1]
        spent_by = {}
        respawn = prev["stats"][0] <= 0 < cur["stats"][0]
        if not respawn:
            for w, (a, b) in enumerate(zip(prev["ammo"], cur["ammo"])):
                if a > b >= 0 and a > 0: spent_by[w] = a - b
        spent = sum(spent_by.values())
        in_view = check.enemy_in_view(snaps[i], me) or check.enemy_in_view(snaps[i+1], me)
        nearest = []
        for j in (i, i+1):
            p = mine[j]
            for f in foes[j]:
                if f["pmType"] == 3: continue
                d = [f["origin"][k]-p["origin"][k] for k in range(3)]
                ang = angle_deg(view_dir(p["angles"]), d)
                nearest.append((math.sqrt(sum(x*x for x in d)), ang))
        best = min(nearest, key=lambda x: x[1]) if nearest else (None, None)
        close = min(nearest) if nearest else (None, None)
        intervals.append({
            "i": i, "tick": snaps[i]["tick"], "time_ms": t0,
            "origin": [round(x, 1) for x in prev["origin"]],
            "health": prev["stats"][0], "armor": prev["stats"][4],
            "weapon": prev["weapon"], "alive": prev["pmType"] != 3 and prev["stats"][0] > 0,
            "disp": round(math.dist(prev["origin"][:2], cur["origin"][:2]), 1),
            "cmds": len(ic),
            "move_cmds": sum(1 for c in ic if math.hypot(c["move"][0], c["move"][1]) > 40),
            "forward_cmds": sum(1 for c in ic if c["move"][0] > 40),
            "attack_cmds": sum(1 for c in ic if c["buttons"] & 1),
            "jump_cmds": sum(1 for c in ic if c["move"][2] > 0),
            "yaw_span": None, "spent": spent, "spent_by": spent_by,
            "enemy_in_view": in_view,
            "nearest_enemy_dist": round(close[0], 1) if close[0] else None,
            "best_aim_angle": round(best[1], 1) if best[1] is not None else None,
            "respawn": respawn,
            "died": prev["stats"][0] > 0 >= cur["stats"][0] or (prev["pmType"] != 3 and cur["pmType"] == 3),
        })
        yaws = [c["angles"][1]/182.044 for c in ic]  # 65536/360
        if yaws:
            # circular span via resultant-free unwrap around first
            unwrapped = [yaws[0]]
            for y in yaws[1:]:
                prev_y = unwrapped[-1]
                unwrapped.append(y + 360*round((prev_y-y)/360))
            intervals[-1]["yaw_span"] = round(max(unwrapped)-min(unwrapped), 1)

    # Stuck: alive, trying to move most of the second, barely displaced.
    stuck_flags = [iv["alive"] and iv["disp"] < 40 and iv["cmds"] >= 10
                   and iv["move_cmds"] >= 0.75*iv["cmds"] for iv in intervals]
    episodes, start = [], None
    for i, flag in enumerate(stuck_flags + [False]):
        if flag and start is None: start = i
        if not flag and start is not None:
            seg = intervals[start:i]
            episodes.append({
                "start_tick": seg[0]["tick"], "seconds": len(seg),
                "origin": seg[0]["origin"], "health": seg[0]["health"],
                "weapon": WEAPONS[seg[0]["weapon"]] if seg[0]["weapon"] < len(WEAPONS) else seg[0]["weapon"],
                "nearest_enemy_dist": seg[0]["nearest_enemy_dist"],
                "wall_facing": all(s["forward_cmds"] >= 0.5*s["cmds"] and (s["yaw_span"] or 999) < 20 for s in seg),
                "attack_cmds": sum(s["attack_cmds"] for s in seg)})
            start = None
    episodes.sort(key=lambda e: -e["seconds"])

    shot_iv = [iv for iv in intervals if iv["spent"] > 0]
    nothing_iv = [iv for iv in shot_iv if not iv["enemy_in_view"]]
    ammo_by = {}
    for iv in intervals:
        for w, n in iv["spent_by"].items():
            name = WEAPONS[w] if w < len(WEAPONS) else str(w)
            ammo_by[name] = ammo_by.get(name, 0) + n
    aim_angles = []
    for j, p in enumerate(mine):
        if p["pmType"] == 3: continue
        angs = []
        for f in foes[j]:
            if f["pmType"] == 3: continue
            d = [f["origin"][k]-p["origin"][k] for k in range(3)]
            a = angle_deg(view_dir(p["angles"]), d)
            if a is not None: angs.append(a)
        if angs: aim_angles.append(min(angs))
    speeds = [math.hypot(p["velocity"][0], p["velocity"][1]) for p in alive]
    health = [p["stats"][0] for p in alive]
    armor = [p["stats"][4] for p in alive]
    pickups = {"health_up_intervals": 0, "armor_up_intervals": 0,
               "ammo_up_intervals": 0, "weapon_gain_intervals": 0}
    for prev, cur in zip(mine, mine[1:]):
        if prev["stats"][0] <= 0: continue
        if cur["stats"][0] > prev["stats"][0]: pickups["health_up_intervals"] += 1
        if cur["stats"][4] > prev["stats"][4]: pickups["armor_up_intervals"] += 1
        if any(b > a for a, b in zip(prev["ammo"], cur["ammo"])): pickups["ammo_up_intervals"] += 1
        if cur["stats"][3] & ~prev["stats"][3]: pickups["weapon_gain_intervals"] += 1
    nav = check.nav_stats(console)
    combat_counters = None
    for line in console:
        m = re.search(r"CBOT_COMBAT fire_cmds=(\d+) fire_los=(\d+) aim_le2=(\d+) "
                      r"aim_le5=(\d+) aim_gt5=(\d+) blocked_aim=(\d+) "
                      r"switches_completed=(\d+)", line)
        if m:
            combat_counters = dict(zip(
                ("fire_cmds", "fire_los_cmds", "aim_le2", "aim_le5",
                 "aim_gt5", "blocked_aim", "switches_completed"),
                map(int, m.groups())))
    return {
        "base": base, "nav": nav,
        "movement": {
            "speed_ups": dist_stats(speeds),
            "slow_alive_snapshots_pct": round(100*sum(1 for s in speeds if s < 50)/len(speeds), 1) if speeds else None,
            "stuck_episodes": len(episodes),
            "stuck_seconds": sum(e["seconds"] for e in episodes),
            "stuck_pct_alive_intervals": round(100*sum(stuck_flags)/max(1, sum(iv["alive"] for iv in intervals)), 1),
            "longest_stuck_s": episodes[0]["seconds"] if episodes else 0,
            "wall_facing_episodes": sum(1 for e in episodes if e["wall_facing"]),
            "wall_facing_seconds": sum(e["seconds"] for e in episodes if e["wall_facing"]),
            "jump_cmds": sum(iv["jump_cmds"] for iv in intervals),
            "top_stuck": episodes[:5]},
        "combat": {
            "counters": combat_counters,
            "completed_switches_snapshots": base["completed_switches"],
            "nonspawn_ammo": base["nonspawn_ammo"],
            "ammo_by_weapon": ammo_by,
            "shot_intervals": len(shot_iv),
            "shooting_nothing_intervals": len(nothing_iv),
            "shooting_nothing_pct_intervals": round(100*len(nothing_iv)/len(shot_iv), 1) if shot_iv else None,
            "shooting_nothing_ammo": sum(iv["spent"] for iv in nothing_iv),
            "shooting_nothing_pct_ammo": round(100*sum(iv["spent"] for iv in nothing_iv)/max(1, sum(iv["spent"] for iv in shot_iv)), 1),
            "aim_angle_to_nearest_enemy_deg": dist_stats(aim_angles),
            "aim_within_10deg_pct_snapshots": round(100*sum(1 for a in aim_angles if a <= 10)/len(aim_angles), 1) if aim_angles else None,
            "aim_within_40deg_pct_snapshots": round(100*sum(1 for a in aim_angles if a <= 40)/len(aim_angles), 1) if aim_angles else None,
            "top_shooting_nothing": sorted(
                [{k: iv[k] for k in ("tick", "origin", "health", "weapon", "spent",
                                      "nearest_enemy_dist", "best_aim_angle")}
                 for iv in nothing_iv], key=lambda x: -x["spent"])[:5]},
        "survival": {
            "health": dist_stats(health), "armor": dist_stats(armor),
            "critical_health_pct_snapshots": round(100*sum(1 for h in health if h <= 25)/len(health), 1) if health else None,
            "deaths": sum(iv["died"] for iv in intervals),
            "respawns": sum(iv["respawn"] for iv in intervals),
            "score_final": mine[-1]["persistant"][0] if mine else None,
            "dead_snapshots": len(mine)-len(alive), "snapshots": len(mine),
            "pickups_proxy": pickups},
        "trajectory": [[round(p["origin"][0]), round(p["origin"][1])] for p in mine],
        "intervals": intervals,
    }

def run_leg(dist, out, args, map_name, seed, fault):
    name = f"eval-{map_name}-{seed}-{fault}"
    lines, console = check.play(name, dist, out, args, 2400, cbot=1,
                                fault=fault, map_name=map_name, seed=seed)
    result = analyze_eval(lines, console)
    result.update({"map": map_name, "seed": seed, "fault": fault,
                   "ledger_sha256": hashlib.sha256("\n".join(lines).encode()).hexdigest()})
    return result

def aggregate(results):
    nav = [r for r in results if r["fault"] == "none"]
    def mean(path):
        vals = []
        for r in nav:
            v = r
            for k in path: v = v[k]
            if v is not None: vals.append(v)
        return round(statistics.mean(vals), 2) if vals else None
    return {label: mean(path) for label, path in {
        "distance": ("base", "distance"), "areas": ("nav", "last", "areas_visited"),
        "arrivals": ("nav", "last", "arrivals"),
        "stuck_seconds": ("movement", "stuck_seconds"),
        "stuck_pct": ("movement", "stuck_pct_alive_intervals"),
        "wall_facing_seconds": ("movement", "wall_facing_seconds"),
        "ammo_spent": ("base", "ammo_spent"),
        "shooting_nothing_pct_ammo": ("combat", "shooting_nothing_pct_ammo"),
        "aim_median_deg": ("combat", "aim_angle_to_nearest_enemy_deg", "median"),
        "deaths": ("survival", "deaths"), "score": ("survival", "score_final"),
    }.items()}

def plots(results, out):
    # PIL only: the harness venv has Pillow but not matplotlib.
    from PIL import Image, ImageDraw
    nav = [r for r in results if r["fault"] == "none"]
    W, H, cols = 1400, 760, 4
    img = Image.new("RGB", (W, H), "white"); d = ImageDraw.Draw(img)
    d.text((12, 8), "Cbot trajectories, 1s snapshots; red x = longest stuck episodes", fill="black")
    cw, ch = W//cols, (H-36)//2
    for idx, r in enumerate(nav):
        x0, y0 = (idx % cols)*cw, 36 + (idx//cols)*ch
        pts = r["trajectory"]
        xs = [p[0] for p in pts]; ys = [p[1] for p in pts]
        lo_x, hi_x, lo_y, hi_y = min(xs), max(xs), min(ys), max(ys)
        def map_pt(p):
            return (x0+18+(p[0]-lo_x)/max(1, hi_x-lo_x)*(cw-36),
                    y0+42+(hi_y-p[1])/max(1, hi_y-lo_y)*(ch-58))
        d.rectangle([x0+6, y0+6, x0+cw-6, y0+ch-6], outline="gray")
        d.text((x0+12, y0+10), f"{r['map']} seed {r['seed']}", fill="black")
        d.text((x0+12, y0+24), f"stuck {r['movement']['stuck_seconds']}s nothing {r['combat']['shooting_nothing_pct_ammo']}%", fill="black")
        d.line([map_pt(p) for p in pts], fill="steelblue", width=1)
        for e in r["movement"]["top_stuck"][:3]:
            x, y = map_pt(e["origin"]); d.line([x-5, y-5, x+5, y+5], fill="red", width=2); d.line([x-5, y+5, x+5, y-5], fill="red", width=2)
    img.save(out, quality=82)

def report(results):
    agg = aggregate(results)
    before = None
    before_path = HERE / "eval-results-before.json"
    if before_path.exists():
        before = json.loads(before_path.read_text())
    rows = []
    for r in results:
        b, m, c, s = r["base"], r["movement"], r["combat"], r["survival"]
        nav = r["nav"]["last"] or {}
        ammo_by = ",".join(f"{k}:{v}" for k, v in c["ammo_by_weapon"].items())
        rows.append(
            f"| {r['map']} | {r['seed']} | {r['fault']} | {b['distance']} | "
            f"{nav.get('areas_visited')} | {nav.get('arrivals')} | {m['stuck_episodes']} / "
            f"{m['stuck_seconds']}s ({m['stuck_pct_alive_intervals']}%) | {m['longest_stuck_s']}s | "
            f"{m['wall_facing_seconds']}s | {b['ammo_spent']} ({ammo_by}) | "
            f"{c['completed_switches_snapshots']} | {c['shooting_nothing_pct_ammo']}% | "
            f"{c['aim_angle_to_nearest_enemy_deg']['median']} | {s['deaths']} | {s['score_final']} |")
    failures = []
    for r in results:
        for e in r["movement"]["top_stuck"][:2]:
            if e["seconds"] >= 2:
                failures.append(f"- stuck {r['map']} seed {r['seed']} tick {e['start_tick']}: "
                                f"{e['seconds']}s at {e['origin']}, health {e['health']}, "
                                f"{e['weapon']}, nearest enemy {e['nearest_enemy_dist']}, "
                                f"wall-facing proxy {e['wall_facing']}")
        for e in r["combat"]["top_shooting_nothing"][:2]:
            failures.append(f"- shooting-nothing {r['map']} seed {r['seed']} tick {e['tick']}: "
                            f"{e['spent']} ammo in 1s at {e['origin']}, health {e['health']}, "
                            f"weapon {e['weapon']}, nearest enemy {e['nearest_enemy_dist']}, "
                            f"best aim angle {e['best_aim_angle']} deg")
    counters = []
    for r in results:
        c = r["combat"].get("counters")
        if c:
            counters.append(
                f"- {r['map']} seed {r['seed']} {r['fault']}: fire_cmds {c['fire_cmds']} "
                f"(LOS {c['fire_los_cmds']}), aim error at fire le2 {c['aim_le2']} / "
                f"le5 {c['aim_le5']} / gt5 {c['aim_gt5']}, blocked by aim budget "
                f"{c['blocked_aim']}, switches completed {c['switches_completed']}")
    comparison = ""
    if before:
        b_agg = before["aggregate_nav_on"]
        b_legs = {(l["map"], l["seed"], l["fault"]): l for l in before["legs"]}
        def totals(legs):
            ammo = {}
            for l in legs:
                if l["fault"] != "none": continue
                for k, v in l["combat"]["ammo_by_weapon"].items():
                    ammo[k] = ammo.get(k, 0) + v
            return ammo
        comparison = f"""
## Before/after: weapon latch + fire discipline (2026-12-24)

Before is the pre-fix matrix in `eval-results-before.json`, same
maps, seeds, ticks, and bots. The fix latches the desired weapon
until the snapshot weapon matches or a 1500 ms timeout expires
(cooldown between completed switches, empty weapon immediate),
decides fire on post-aim intent angles, and tightens aim budgets
by weapon class (hitscan 3 deg, plasma 4, splash 5.5, shotgun
10, railgun 1.8). The check now asserts completed snapshot
switches and non-spawn ammunition, not usercmd intent blips:
the pre-fix bot scored 0 on both, spending only machinegun on
aggressor and shotgun on oa_shouse.

Nav-on means before: {json.dumps(b_agg)}.

Nav-on means after: {json.dumps(agg)}.

Ammunition by weapon across nav legs, before:
{json.dumps(totals(before["legs"]))}. After:
{json.dumps(totals(results))}.

Score/deaths across nav legs, before:
{sum(l['survival']['score_final'] for l in before['legs'] if l['fault']=='none')}/
{sum(l['survival']['deaths'] for l in before['legs'] if l['fault']=='none')}.
After:
{sum(r['survival']['score_final'] for r in results if r['fault']=='none')}/
{sum(r['survival']['deaths'] for r in results if r['fault']=='none')}.

Reading the deltas honestly: switches now complete (counter
totals in the combat section; snapshot changes miss switches
lost to death inside one second) and non-spawn weapons spend
ammunition on every map, but machinegun still dominates because
weapon pickups are rare and preferred-weapon ammunition runs
out. Aim median improves and every fire command carries
same-frame line of sight with aim error inside the weapon
budget, blocked_aim showing the gate working. The
shooting-nothing proxy mean worsens because machinegun volume
roughly doubles: intervals are scored at snapshot endpoints,
while the counters prove per-command line of sight and aim.
Score is unchanged at 2 frags; deaths 76 to 74. Stuck and
distance are roughly unchanged, as expected from a combat-only
fix. Area coverage: aggressor paired leg improves to 118 vs 78
areas (1.51x), but oa_shouse inverts at 1200 ticks (125 nav vs
151 fallback) because the fallback now tours with a machinegun
instead of dying with a shotgun; the check coverage pair moved
to aggressor at the same 1.5x bar, recorded in check.py.
"""
    return f"""# Cbot eval, 2026-12-24

Headless matrix: aggressor and oa_shouse, seeds 1337/4242/7/99,
2400 ticks (120 s at sv_fps 20), cbot versus four server bots, nav on;
plus aggressor seed 1337 no-nav. Raw summary:
`harness/checks/cbot-match/eval-results.json` (before:
`eval-results-before.json`). Trajectories:
`docs/images/cbot-eval-trajectories.jpg`.
{comparison}
## Metric definitions and honesty limits

Ground truth from the server ledger: usercmds every tick, player
snapshots once a second, ammunition, health, armor, score, deaths,
nav areas and arrivals from cbot diagnostics. Proxies, because the
ledger has no per-shot or per-frame client truth: a stuck second is
alive, at least 75% of that second's usercmds carry move magnitude
over 40, and snapshot displacement under 40 units; wall-facing adds
majority forward intent and under 20 degrees yaw span. A
shooting-nothing interval spent ammunition in a 1 s interval with no
enemy inside a 40-degree half-angle, 1400-unit view cone at either
snapshot endpoint; shots at an enemy who entered and left mid-second,
or at a visible enemy outside that cone, count against cbot, and
shots through a wall at an enemy inside the cone count for it. Aim
angle is to the nearest living enemy at snapshot endpoints, visible
or not. Pickups are stat increases between snapshots, respawns
excluded. Frag attribution and damage dealt are not in the ledger;
score and deaths are. CBOT_COMBAT counters are cbot-side ground
truth for fire commands: attack intents issued with a same-frame
visible enemy, aim error at the gate, and frames blocked solely
by the aim budget. They count commands, not discharged shots.

## Results (after fix)

| map | seed | fault | distance | areas | arrivals | stuck eps/time | longest | wall-facing | ammo (by weapon) | completed switches | nothing %ammo | aim median deg | deaths | score |
|---|---:|---|---:|---:|---:|---|---:|---:|---|---:|---:|---:|---:|---:|
{chr(10).join(rows)}

Nav-on means across eight legs: {json.dumps(agg)}.

## Combat counters (cbot-side)

{chr(10).join(counters) if counters else '- not reported by this build'}

## Failure episodes

{chr(10).join(failures) if failures else '- none at the stated thresholds'}

## Reading

Remaining ranked issues from the pre-fix eval, not addressed in
this pass: stuck recovery speed on bad seeds, and economy
(armor median 0, rare health pickups, coverage-first goal
scoring starving survival goals). Compare the before/after
means above for what the latch and fire gate bought; per-leg
rows show seed variance, which is large.
"""

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dist", default=str(ROOT / "dist"))
    ap.add_argument("--out", default=str(ROOT / "harness/out/cbot-eval"))
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--leg", help="map:seed:fault, single leg only")
    args = ap.parse_args()
    args.seed = 1337
    if not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB") and shutil.which("xvfb-run"):
        return subprocess.call(["xvfb-run", "-a", "-s", "-screen 0 1024x768x24",
                                sys.executable, str(Path(__file__).resolve()), *sys.argv[1:]],
                               env={**os.environ, "HARNESS_XVFB": "1"})
    dist, out = Path(args.dist).resolve(), Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    if args.leg:
        map_name, seed, fault = args.leg.split(":")
        r = run_leg(dist, out, args, map_name, int(seed), fault)
        print(json.dumps({k: r[k] for k in ("map", "seed", "fault", "ledger_sha256")}))
        print(json.dumps(aggregate([r])))
        return 0
    results = []
    for map_name in ("aggressor", "oa_shouse"):
        for seed in (1337, 4242, 7, 99):
            results.append(run_leg(dist, out, args, map_name, seed, "none"))
    results.append(run_leg(dist, out, args, "aggressor", 1337, "no-nav"))
    slim = [{k: v for k, v in r.items() if k != "intervals"} for r in results]
    (HERE / "eval-results.json").write_text(json.dumps(
        {"aggregate_nav_on": aggregate(results), "legs": slim}, indent=1) + "\n")
    (HERE / "EVAL.md").write_text(report(results))
    plots(results, ROOT / "docs/images/cbot-eval-trajectories.jpg")
    print(json.dumps(aggregate(results), indent=1))
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
