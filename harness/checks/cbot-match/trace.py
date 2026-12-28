#!/usr/bin/env python3
"""Cbot event-trace capture + scrubber.

One headless match with cl_cbot_debug 2: the shim prints one
CBOT_FRAME line per decision (bot state, intent, target/LOS/aim/
fire/blocked diagnostics, nav goal, snapshot entities cbot was
handed). Screenshots every 5 ticks via screenshotJPEG. Output is
a self-contained HTML scrubber: event list (fire bursts, stuck,
deaths, kills, pickups, weapon switches, cliff falls), +-30
frame window scrubbing, top-down AAS-area map with oriented
entity wedges, screenshot, decision state, entity table.

  trace.py [--map aggressor] [--seed 1337] [--ticks 2400]
           [--out DIR]   (default ~/workspace/your_files/cbot-event-scrubber)

Requires a profiling build: IDT3_CBOT=1 ./tools/build.sh first.
The default distribution build excludes cbot and cannot produce
CBOT_FRAME lines; this fails up front on such a dist.

Data honesty: frames are client decisions at sv_fps 20; entity
positions are snapshot origins (PVS set cbot saw), health/score
joined from the 1 s server ledger snapshots; LOS is cbot's own
same-frame sweep verdict for its target only, other entities
show range/bearing/aim error computed from snapshot geometry.
"""
import argparse, base64, io, json, math, os, re, shutil, struct
import subprocess, sys, zipfile
from pathlib import Path
from types import SimpleNamespace

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
sys.path.insert(0, str(HERE)); sys.path.insert(0, str(ROOT / "harness"))
import check, smoke  # noqa: E402

WEAPONS = ["none","gauntlet","machinegun","shotgun","grenade","rocket",
           "lightning","railgun","plasma","bfg","grapple","nailgun",
           "prox","chaingun"]
BLOCKED = {0:"firing",1:"switching weapon",2:"no ammo",3:"out of range",
           4:"aim budget",5:"no visible enemy",6:"dead/inactive"}

def script(map_name, ticks, bots=4):
    lines = ["set con_notifylines 0"] + [f"set {k} {v}" for k, v in check.SERVER.items()]
    lines += [f"map {map_name}", "wait 5"]
    for name, skill in check.BOTS[:bots]:
        lines += [f"addbot {name} {skill}", "wait 5"]
    lines += ["team free", "wait 5", "+forward"]
    t = 0
    while t < ticks:
        lines += [f"screenshotJPEG trace-{t:04d}", "wait 5"]
        t += 5
    return "\n".join(lines) + "\n"

def play(dist, out, args):
    cfg = out / "cbot-trace.cfg"; cfg.write_text(script(args.map, args.ticks, args.bots))
    cmds = [f"+set {k} {v}" for k, v in check.STARTUP.items()]
    cmds += [f"+set harness_seed {args.seed}",
             f"+set harness_match {args.ticks}",
             f"+set harness_match_out {check.LEDGER}",
             "+set harness_match_fault none",
             f"+set harness_match_fault_tick {check.FAULT_TICK}",
             "+set cl_cbot 1", "+set cl_cbot_seed 0",
             "+set cl_cbot_debug 2", "+set con_notifylines 0", "+set harness_cbot_fault none",
             "+exec cbot-trace.cfg"]
    files = {check.LEDGER: b""}
    smoke.PORT = check.free_port()
    console, shots = smoke.run_engine(
        SimpleNamespace(browser="firefox", full=False, timeout=args.timeout),
        cmds, dist, memfs_out=files,
        extra_files=[("cbot-trace.cfg", "/baseoa", str(cfg))],
        stop_when=lambda con, _: any("HARNESS_MATCH_DONE" in x for x in con))
    (out / "console.log").write_text("\n".join(console))
    (out / "ledger.jsonl").write_bytes(files[check.LEDGER])
    if not any("HARNESS_MATCH_DONE" in x for x in console):
        raise SystemExit("match did not finish:\n" + "\n".join(console[-15:]))
    return files[check.LEDGER].decode().splitlines(), console, shots


STATE_FIELDS = ["goal_kind","goal_entity","goal_x","goal_y","goal_z",
 "goal_until","route_goal_x","route_goal_y","route_goal_z","route_until",
 "repath_at","target_client","last_seen","aim_pitch","aim_yaw",
 "aim_err_pitch","aim_err_yaw","desired_until","next_switch",
 "anchor_x","anchor_y","anchor_z","anchor_at","stuck_count",
 "recovery_until","recovery_yaw","recovery_back","blacklist_count",
 "roam_yaw","roam_pitch","roam_until","current_area","visited","rng_lo"]
def parse_state(s):
    if not s: return {}
    vals = s.split(",")
    out = {}
    for k, v in zip(STATE_FIELDS, vals):
        out[k] = float(v) if "." in v else int(v)
    return out

FRAME_RE = re.compile(r"CBOT_FRAME (.*)")
def parse_frames(console):
    frames, seen = [], set()
    for line in console:
        m = FRAME_RE.search(line)
        if not m: continue
        kv = dict(p.split("=", 1) for p in m.group(1).split(" ") if "=" in p)
        dec = int(kv["decides"])
        if dec in seen: continue
        seen.add(dec)
        vec = lambda s: [float(x) for x in s.split(",")]
        ents = []
        if kv.get("ents"):
            for e in kv["ents"].split(";"):
                f = e.split(",")
                ents.append({"id": int(f[0]), "etype": int(f[1]),
                             "client": int(f[2]), "pos": [float(x) for x in f[3:6]],
                             "yaw": float(f[6]), "weapon": int(f[7]),
                             "model": int(f[8]), "event": int(f[9])})
        intent = [int(x) for x in kv["intent"].split(",")]
        frames.append({
            "i": len(frames), "t": int(kv["t"]), "snap": int(kv["snap"]),
            "pos": vec(kv["pos"]), "vel": vec(kv["vel"]),
            "pitch": float(kv["view"].split(",")[0]),
            "yaw": float(kv["view"].split(",")[1]),
            "health": int(kv["health"]), "armor": int(kv["armor"]),
            "weapon": int(kv["weapon"]), "ammo": int(kv["ammo"]),
            "intent": {"forward": intent[0], "right": intent[1],
                       "up": intent[2], "buttons": intent[3],
                       "weapon": intent[4]},
            "target": int(kv["target"]), "range": float(kv["range"]),
            "aim_err": float(kv["aim"]), "los": int(kv["los"]),
            "fire": int(kv["fire"]), "blocked": int(kv["blocked"]),
            "desired": int(kv["desired"]), "nav": int(kv["nav"]),
            "goal": vec(kv["goal"]), "wp": vec(kv["wp"]),
            "step": kv["step"], "areas": int(kv["areas"]),
            "arrivals": int(kv["arrivals"]), "ground": int(kv["ground"]),
            "pm": int(kv["pm"]), "ents": ents,
            "snap_age": int(kv["t"]) - int(kv["snap"]),
            "state": parse_state(kv.get("state", ""))})
    frames.sort(key=lambda f: f["t"])
    for i, f in enumerate(frames): f["i"] = i
    return frames

def join_ledger(frames, lines):
    events = [json.loads(x) for x in lines]
    snaps = [e for e in events if e["t"] == "snap"]
    me = next(p["c"] for s in snaps for p in s["players"] if not p["bot"])
    # nearest snapshot player state per client, for health/score
    def nearest(t):
        return min(snaps, key=lambda s: abs(s["time"] - t)) if snaps else None
    for f in frames:
        s = nearest(f["t"])
        f["score"] = None
        if s:
            by_client = {p["c"]: p for p in s["players"]}
            if me in by_client:
                f["score"] = by_client[me]["persistant"][0]
            for e in f["ents"]:
                p = by_client.get(e["client"]) if e["etype"] == 1 else None
                e["health"] = p["stats"][0] if p else None
                e["score"] = p["persistant"][0] if p else None
        # derived per-entity geometry vs bot view
        for e in f["ents"]:
            d = [e["pos"][k] - f["pos"][k] for k in range(3)]
            e["range"] = round(math.sqrt(sum(x*x for x in d)))
            bearing = math.degrees(math.atan2(d[1], d[0]))
            rel = (bearing - f["yaw"] + 180) % 360 - 180
            e["rel_bearing"] = round(rel, 1)
            horiz = math.hypot(d[0], d[1]) or 1
            pitch_to = -math.degrees(math.atan2(d[2], horiz))
            e["aim_err"] = round(max(abs(rel), abs(pitch_to - f["pitch"])), 1)
            e["is_target"] = e["client"] == f["target"] and e["etype"] == 1
    return me, snaps

def detect_events(frames):
    ev = []
    def add(kind, i, note=""):
        ev.append({"type": kind, "frame": i, "t": frames[i]["t"],
                   "note": note, "window": [max(0, i-30),
                                            min(len(frames)-1, i+30)]})
    prev_fire = 0
    for i, f in enumerate(frames):
        if f["fire"] and not prev_fire:
            add("fire", i, f"{WEAPONS[f['weapon']]} target {f['target']} "
                           f"range {f['range']:.0f} aim {f['aim_err']:.1f}deg")
        prev_fire = f["fire"]
        if i and frames[i-1]["health"] > 0 >= f["health"]:
            add("death", i, f"score {f['score']}")
        if i and frames[i-1]["health"] <= 0 < f["health"]:
            add("respawn", i)
        if i and f["weapon"] != frames[i-1]["weapon"] and f["health"] > 0:
            add("weapon_switch", i, f"{WEAPONS[frames[i-1]['weapon']]} -> "
                                    f"{WEAPONS[f['weapon']]}")
        if i and f["score"] is not None and frames[i-1]["score"] is not None \
                and f["score"] > frames[i-1]["score"]:
            add("kill", i, f"score {frames[i-1]['score']} -> {f['score']}")
        if i and f["health"] > frames[i-1]["health"] > 0:
            add("pickup", i, f"health {frames[i-1]['health']} -> {f['health']}")
        if i and f["armor"] > frames[i-1]["armor"] and f["health"] > 0:
            add("pickup", i, f"armor {frames[i-1]['armor']} -> {f['armor']}")
        # cliff fall: fast downward, airborne, big z drop ahead
        if f["vel"][2] < -450 and f["ground"] >= 1022:
            if not ev or ev[-1]["type"] != "cliff_fall" or i - ev[-1]["frame"] > 40:
                add("cliff_fall", i, f"vz {f['vel'][2]:.0f} z {f['pos'][2]:.0f}")
    # stuck: move intent, <40u displacement over next 20 frames (1s)
    i = 0
    while i < len(frames) - 20:
        seg = frames[i:i+20]
        moving = sum(1 for f in seg if abs(f["intent"]["forward"]) > 40
                     or abs(f["intent"]["right"]) > 40)
        disp = math.dist(seg[0]["pos"][:2], seg[-1]["pos"][:2])
        if moving >= 15 and disp < 40 and seg[0]["health"] > 0:
            j = i + 20
            while j < len(frames) - 20 and math.dist(
                    frames[j]["pos"][:2], seg[0]["pos"][:2]) < 60:
                j += 20
            add("stuck", i, f"{(j-i)/20:.0f}s at "
                            f"{[round(x) for x in seg[0]['pos']]} "
                            f"yaw {seg[0]['yaw']:.0f} goal "
                            f"{[round(x) for x in seg[0]['goal']]}")
            i = j
        else:
            i += 5
    ev.sort(key=lambda e: e["frame"])
    for n, e in enumerate(ev): e["id"] = n
    return ev

def aas_areas(dist, map_name):
    try:
        z = zipfile.ZipFile(dist / "baseoa" / "harness.pk3")
        data = bytearray(z.read(f"maps/{map_name}.aas"))
    except Exception:
        return []
    if len(data) < 124: return []
    version = struct.unpack_from("<i", data, 4)[0]
    if version == 5:
        for i in range(8, 124):
            data[i] ^= ((i - 8) * 119) & 0xFF
    # header: ident, version, checksum, 14 lumps (offset,length)
    off, length = struct.unpack_from("<ii", data, 12 + 7 * 8)
    areas = []
    for k in range(length // 48):
        base = off + k * 48
        mins = struct.unpack_from("<3f", data, base + 12)
        maxs = struct.unpack_from("<3f", data, base + 24)
        center = struct.unpack_from("<3f", data, base + 36)
        if maxs[0] > mins[0]:
            areas.append({"mins": [round(x) for x in mins],
                          "maxs": [round(x) for x in maxs],
                          "center": [round(x) for x in center]})
    return areas

def shrink_shots(shots, ticks):
    from PIL import Image
    out = {}
    for name, data in sorted(shots.items()):
        m = re.search(r"trace-(\d+)", name)
        if not m or int(m.group(1)) % 10: continue
        try:
            img = Image.open(io.BytesIO(data)).convert("RGB")
        except Exception:
            continue
        img = img.crop((0, int(img.height*0.09), img.width, img.height))
        img.thumbnail((256, 192))
        buf = io.BytesIO(); img.save(buf, "JPEG", quality=52)
        out[int(m.group(1))] = base64.b64encode(buf.getvalue()).decode()
    return out

def analyze(frames, events):
    fire = [f for f in frames if f["fire"]]
    bursts = [e for e in events if e["type"] == "fire"]
    by_weapon = {}
    for f in fire:
        by_weapon[WEAPONS[f["weapon"]]] = by_weapon.get(WEAPONS[f["weapon"]], 0) + 1
    blocked = {}
    for f in frames:
        if f["target"] >= 0 and not f["fire"]:
            blocked[BLOCKED[f["blocked"]]] = blocked.get(BLOCKED[f["blocked"]], 0) + 1
    return {
        "frames": len(frames), "fire_frames": len(fire),
        "fire_bursts": len(bursts), "fire_by_weapon": by_weapon,
        "fire_aim_err_median": sorted(f["aim_err"] for f in fire)[len(fire)//2] if fire else None,
        "fire_range_median": sorted(f["range"] for f in fire)[len(fire)//2] if fire else None,
        "target_visible_frames": sum(1 for f in frames if f["target"] >= 0),
        "blocked_with_target": blocked,
        "events": {t: sum(1 for e in events if e["type"] == t)
                   for t in sorted({e["type"] for e in events})},
        "deaths": sum(1 for e in events if e["type"] == "death"),
        "kills_score_events": sum(1 for e in events if e["type"] == "kill"),
        "final_score": frames[-1]["score"] if frames else None,
    }

HTML = r"""<!doctype html><meta charset="utf-8">
<title>cbot event trace</title>
<style>
body{font-family:system-ui;margin:0;background:#111;color:#ddd;display:flex;height:100vh}
#side{width:300px;overflow:auto;border-right:1px solid #333;padding:8px}
#main{flex:1;display:flex;flex-direction:column;padding:8px;gap:8px;min-width:0}
.ev{padding:4px 6px;cursor:pointer;border-radius:4px;font-size:13px}
.ev:hover{background:#222}.ev.sel{background:#264}
.tag{font-weight:700}.fire{color:#fa6}.stuck{color:#f66}.death{color:#f4f}
.kill{color:#6f6}.cliff_fall{color:#6cf}.pickup{color:#ff6}
#row{display:flex;gap:8px;flex:1;min-height:0}
canvas{background:#181818;border:1px solid #333}
#shot{width:420px;max-width:38%;object-fit:contain;background:#000}
#info{flex:1;min-width:190px;font-size:13px;white-space:pre-wrap;overflow:auto;max-height:32vh}
table{border-collapse:collapse;font-size:12px}td,th{padding:2px 6px;border-bottom:1px solid #333}
button,select{background:#222;color:#ddd;border:1px solid #444;padding:4px 10px}
input[type=range]{flex:1}
</style>
<div id="side"><h3 id="title"></h3><div id="summary"></div>
<select id="filter"><option value="">all events</option></select>
<div id="events"></div></div>
<div id="main">
<div style="display:flex;gap:8px;align-items:center">
<button id="play">play</button><button id="prevEv">&lt; event</button>
<button id="nextEv">event &gt;</button>
<input type="range" id="scrub" min="0" value="0"><span id="pos"></span>
<select id="speed"><option>0.25</option><option>0.5</option>
<option selected>1</option><option>2</option><option>4</option></select></div>
<canvas id="timeline" width="1100" height="36" style="width:100%"></canvas>
<div id="row"><canvas id="map" width="720" height="560"></canvas>
<img id="shot"><div id="info"></div></div>
<div id="state" style="font-size:12px"></div><div id="ents"></div></div>
<script>
const D=__DATA__;
const $=id=>document.getElementById(id);
let cur=0, selEv=-1, playing=false;
$('title').textContent=`cbot trace ${D.map} seed ${D.seed}`;
$('summary').innerHTML='<pre>'+JSON.stringify(D.analysis,null,1)+'</pre>';
const types=[...new Set(D.events.map(e=>e.type))];
types.forEach(t=>{let o=document.createElement('option');o.value=t;o.textContent=t;$('filter').append(o)});
function evList(){const f=$('filter').value;$('events').innerHTML='';
 D.events.forEach(e=>{if(f&&e.type!==f)return;let d=document.createElement('div');
  d.className='ev'+(e.id===selEv?' sel':'');
  d.innerHTML=`<span class="tag ${e.type}">${e.type}</span> f${e.frame} t${(e.t/1000).toFixed(1)}s ${e.note}`;
  d.onclick=()=>{selEv=e.id;cur=e.frame;draw()};$('events').append(d)})}
$('filter').onchange=evList;
const xs=[],ys=[];D.areas.forEach(a=>{xs.push(a.mins[0],a.maxs[0]);ys.push(a.mins[1],a.maxs[1])});
D.frames.forEach(f=>{xs.push(f.pos[0]);ys.push(f.pos[1])});
const lo=[Math.min(...xs),Math.min(...ys)],hi=[Math.max(...xs),Math.max(...ys)];
const cv=$('map'),ctx=cv.getContext('2d');
function P(p){return[20+(p[0]-lo[0])/(hi[0]-lo[0])*(cv.width-40),
 cv.height-20-(p[1]-lo[1])/(hi[1]-lo[1])*(cv.height-40)]}
function wedge(p,yaw,color,r=9){const[x,y]=P(p),a=-yaw*Math.PI/180;
 ctx.fillStyle=color;ctx.beginPath();ctx.moveTo(x+Math.cos(a)*r,y+Math.sin(a)*r);
 ctx.lineTo(x+Math.cos(a+2.5)*r*.7,y+Math.sin(a+2.5)*r*.7);
 ctx.lineTo(x+Math.cos(a-2.5)*r*.7,y+Math.sin(a-2.5)*r*.7);ctx.fill();
 ctx.beginPath();ctx.arc(x,y,2.5,0,7);ctx.fill()}
function draw(){const f=D.frames[cur];$('scrub').max=D.frames.length-1;$('scrub').value=cur;
 $('pos').textContent=`frame ${cur}/${D.frames.length-1} t=${(f.t/1000).toFixed(2)}s`;
 ctx.clearRect(0,0,cv.width,cv.height);
 ctx.fillStyle='#1d2a1d';D.areas.forEach(a=>{const[x1,y1]=P([a.mins[0],a.maxs[1]]);
  const[x2,y2]=P([a.maxs[0],a.mins[1]]);ctx.fillRect(x1,y1,x2-x1,y2-y1)});
 ctx.strokeStyle='#345';ctx.beginPath();
 D.frames.slice(Math.max(0,cur-200),cur+1).forEach((g,i)=>{const[x,y]=P(g.pos);
  i?ctx.lineTo(x,y):ctx.moveTo(x,y)});ctx.stroke();
 // goal + waypoint
 ctx.strokeStyle='#ff6';ctx.beginPath();let[x,y]=P(f.pos);ctx.moveTo(x,y);
 [x,y]=P(f.wp);ctx.lineTo(x,y);[x,y]=P(f.goal);ctx.lineTo(x,y);ctx.stroke();
 ctx.fillStyle='#ff6';ctx.fillRect(x-3,y-3,6,6);
 // bot FOV cone
 const[bx,by]=P(f.pos),a=-f.yaw*Math.PI/180;
 ctx.fillStyle='rgba(255,200,80,.13)';ctx.beginPath();ctx.moveTo(bx,by);
 ctx.arc(bx,by,150,a-.7,a+.7);ctx.fill();
 f.ents.forEach(e=>{if(e.etype===2){const[ex,ey]=P(e.pos);
   ctx.fillStyle='#888';ctx.fillRect(ex-2,ey-2,4,4);return}
  const[ex,ey]=P(e.pos);
  ctx.strokeStyle=e.is_target?(f.los?'#6f6':'#f66'):'#444';
  ctx.beginPath();ctx.moveTo(bx,by);ctx.lineTo(ex,ey);ctx.stroke();
  wedge(e.pos,e.yaw,e.is_target?'#f66':'#69f');
  if(e.is_target){ctx.strokeStyle='#fff';ctx.beginPath();ctx.arc(ex,ey,13,0,7);ctx.stroke()}
  ctx.fillStyle='#ddd';ctx.fillText('c'+e.client+(e.health!=null?' '+e.health:''),ex+8,ey-6);
  if(e.health!=null){ctx.fillStyle='#333';ctx.fillRect(ex-10,ey+8,20,3);
   ctx.fillStyle='#6f6';ctx.fillRect(ex-10,ey+8,20*Math.max(0,e.health)/100,3)}});
 wedge(f.pos,f.yaw,f.fire?'#fff':'#fc6',12);
 ctx.strokeStyle='#6cf';ctx.beginPath();ctx.moveTo(bx,by);
 ctx.lineTo(bx+f.vel[0]*.15,by-f.vel[1]*.15);ctx.stroke();
 const shot=D.shots[Math.floor(cur/5)*5]||D.shots[Object.keys(D.shots).reduce((b,k)=>Math.abs(k-cur)<Math.abs(b-cur)?k:b,0)];
 if(shot)$('shot').src='data:image/jpeg;base64,'+shot;
 $('info').textContent=
`health ${f.health} armor ${f.armor} score ${f.score}
weapon ${D.weapons[f.weapon]} ammo ${f.ammo} desired ${D.weapons[f.desired]||f.desired}
intent f${f.intent.forward} r${f.intent.right} up${f.intent.up} btn${f.intent.buttons} wpn${f.intent.weapon}
view pitch ${f.pitch.toFixed(1)} yaw ${f.yaw.toFixed(1)} vel ${f.vel.map(v=>v.toFixed(0))}
target ${f.target} range ${f.range.toFixed(0)} aim_err ${f.aim_err.toFixed(2)} los ${f.los}
fire ${f.fire} blocked ${D.blocked[f.blocked]}
nav ${f.nav} goal ${f.goal.map(v=>v.toFixed(0))} wp ${f.wp.map(v=>v.toFixed(0))}
route step ${f.step} areas ${f.areas} arrivals ${f.arrivals} ground ${f.ground} pm ${f.pm}`;
 let h='<table><tr><th>ent</th><th>kind</th><th>range</th><th>rel bearing</th><th>aim err</th><th>health</th><th>weapon</th><th>target</th></tr>';
 f.ents.forEach(e=>{h+=`<tr><td>${e.id}/c${e.client}</td><td>${e.etype===1?'player':'item'}</td><td>${e.range}</td><td>${e.rel_bearing}</td><td>${e.aim_err}</td><td>${e.health??''}</td><td>${D.weapons[e.weapon]||e.weapon}</td><td>${e.is_target?'YES':''}</td></tr>`});
 $('ents').innerHTML=h+'</table>';drawTimeline();
 const prev=D.frames[Math.max(0,cur-1)],st=f.state||{},pst=prev.state||{};
 let sh='<b>inputs</b> snap_age '+f.snap_age+'ms ents_visible '+f.ents.length+
  ' players '+f.ents.filter(e=>e.etype===1).length+'<br><b>internal state</b> (changed highlighted)<br>';
 for(const k in st){const ch=JSON.stringify(st[k])!==JSON.stringify(pst[k]);
  sh+='<span style="'+(ch?'background:#553;color:#fff':'')+'">'+k+'='+st[k]+'</span> '}
 sh+='<br><b>output</b> intent angles '+f.pitch.toFixed(1)+','+f.yaw.toFixed(1)+
  ' buttons '+f.intent.buttons+' weapon '+D.weapons[f.intent.weapon]+
  ' move '+f.intent.forward+','+f.intent.right+','+f.intent.up+
  ' fire '+f.fire+' blocked '+D.blocked[f.blocked];
 $('state').innerHTML=sh;evList()}
$('scrub').oninput=e=>{cur=+e.target.value;draw()};
function stepEv(d){const f=$('filter').value;
 const list=D.events.filter(e=>!f||e.type===f);
 const n=list.find(e=>d>0?e.frame>cur:e.frame<cur)||list[d>0?0:list.length-1];
 if(n){selEv=n.id;cur=n.frame;draw()}}
$('nextEv').onclick=()=>stepEv(1);$('prevEv').onclick=()=>stepEv(-1);
$('play').onclick=()=>{playing=!playing;$('play').textContent=playing?'pause':'play'};
let acc=0;setInterval(()=>{if(!playing)return;acc+=parseFloat($('speed').value);
 while(acc>=1&&cur<D.frames.length-1){cur++;acc--}draw()},50);
const tl=$('timeline'),tx=tl.getContext('2d');
function drawTimeline(){tx.clearRect(0,0,tl.width,tl.height);
 tx.fillStyle='#222';tx.fillRect(0,14,tl.width,8);
 const cols={fire:'#fa6',stuck:'#f66',death:'#f4f',kill:'#6f6',
  pickup:'#ff6',weapon_switch:'#aaa',cliff_fall:'#6cf',respawn:'#888'};
 D.events.forEach(e=>{tx.fillStyle=cols[e.type]||'#fff';
  tx.fillRect(e.frame/(D.frames.length-1)*tl.width,4,2,28)});
 tx.fillStyle='#fff';tx.fillRect(cur/(D.frames.length-1)*tl.width,0,2,36)}
tl.onclick=e=>{const r=tl.getBoundingClientRect();
 const f=Math.round((e.clientX-r.left)/r.width*(D.frames.length-1));
 const near=D.events.reduce((b,ev)=>Math.abs(ev.frame-f)<Math.abs(b.frame-f)?ev:b,D.events[0]);
 cur=(near&&Math.abs(near.frame-f)<15)?near.frame:f;
 if(near)selEv=near.id;draw()};
document.onkeydown=e=>{if(e.key==='ArrowRight'){cur=Math.min(D.frames.length-1,cur+(e.shiftKey?10:1));draw()}
 if(e.key==='ArrowLeft'){cur=Math.max(0,cur-(e.shiftKey?10:1));draw()}
 if(e.key===' '){e.preventDefault();$('play').click()}};
draw();
</script>"""

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--map", default="aggressor")
    ap.add_argument("--seed", type=int, default=1337)
    ap.add_argument("--ticks", type=int, default=2400)
    ap.add_argument("--bots", type=int, default=4)
    ap.add_argument("--dist", default=str(ROOT / "dist-debug"))
    ap.add_argument("--timeout", type=int, default=300)
    ap.add_argument("--out", default=str(Path.home() /
                    "workspace/your_files/cbot-event-scrubber"))
    ap.add_argument("--capture-out", default=str(ROOT / "harness/out/cbot-trace"))
    args = ap.parse_args()
    if not os.environ.get("DISPLAY") and not os.environ.get("HARNESS_XVFB") \
            and shutil.which("xvfb-run"):
        return subprocess.call(["xvfb-run", "-a", "-s",
                                "-screen 0 1024x768x24", sys.executable,
                                str(Path(__file__).resolve()), *sys.argv[1:]],
                               env={**os.environ, "HARNESS_XVFB": "1"})
    dist, out, cap = Path(args.dist), Path(args.out), Path(args.capture_out)
    check.require_cbot_build(dist)
    out.mkdir(parents=True, exist_ok=True); cap.mkdir(parents=True, exist_ok=True)
    lines, console, shots = play(dist, cap, args)
    frames = parse_frames(console)
    if len(frames) < args.ticks * 0.8:
        raise SystemExit(f"only {len(frames)} CBOT_FRAME lines for "
                         f"{args.ticks} ticks; debug print missing? "
                         "Build with IDT3_CBOT=1 ./tools/build.sh")
    me, snaps = join_ledger(frames, lines)
    events = detect_events(frames)
    data = {"map": args.map, "seed": args.seed, "ticks": args.ticks,
            "me": me, "bots": args.bots, "weapons": WEAPONS, "blocked": BLOCKED,
            "frames": frames, "events": events,
            "areas": aas_areas(dist, args.map),
            "shots": shrink_shots(shots, args.ticks),
            "analysis": analyze(frames, events)}
    (out / "data.json").write_text(json.dumps(
        {k: v for k, v in data.items() if k != "shots"}))
    html = HTML.replace("__DATA__", json.dumps(data, separators=(",", ":")))
    (out / "index.html").write_text(html)
    print(json.dumps(data["analysis"], indent=1))
    print(f"frames={len(frames)} events={len(events)} "
          f"areas={len(data['areas'])} shots={len(data['shots'])} "
          f"html={out/'index.html'} ({(out/'index.html').stat().st_size} bytes)")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
