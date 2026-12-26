# Match viewer event schema (versioned contract)

Status: schema_version 2, aggregation_version 3. This is the
contract between record producers, the store loader
(`harness/match-viewer/store.py`), SQL consumers (UI panels,
CLI, REST, agents), and record v2. Changes follow the versioning
rules below; the catalog body is grounded in code (issue #18).
Schema-1 records still load (derived events only); schema-2
records add host-observation widening (Ryan, host-only,
2026-12-25): full player rows and entity event/item change
rows, no guest QVM change.

## Versioning

- `schema_version`: record + event envelope/payload contract.
  Bump on any breaking change: removed/renamed event type or
  payload field, changed field meaning or type, envelope change.
  Additive changes (new event type, new optional payload field)
  do not bump, but must be documented here in the same change.
- `aggregation_version`: derived-event and summary computation.
  Bump when derivation logic changes what rows a given record
  produces (stall thresholds, frag derivation, summary SQL), so
  cached DBs can be invalidated and numbers compared honestly.
  Both versions ride every summary/runs response.
- A type keeps its name when it graduates derived -> recorded;
  only provenance and payload completeness change.

## Envelope (schema_version 2)

| field | type | meaning |
|---|---|---|
| run_id | string | record content hash (sha256 prefix); dedupe key |
| tick | int | 1-based match tick, 20 Hz |
| seat | int \| null | actor track within run; null = match-level |
| bot_id | string (UUIDv5) | cross-match bot identity within a map: fixed namespace over map identity (name + BSP checksum when known, name fallback) + bot name. GROUP BY bot_id aggregates a bot across matches; backend/difficulty stay separate columns |
| type | string | catalog type below |
| backend | string \| null | actor lib: `c` \| `rust` |
| difficulty | int \| null | actor skill |
| provenance | string | `recorded` \| `derived` |
| payload | JSON object | per-type schema below |

Frames table mirrors the envelope keys (run_id, tick, seat,
bot_id) plus origin/velocity/yaw/hp/armor/weapon/score.
Tracks key (run_id, seat) with bot_id, name label, backend,
difficulty. Runs carry map, bsp_checksum, seed, ticks, gametype,
schema, enabled, label.

## Derived-now payload schemas (pinned by tests)

| type | payload fields | derivation |
|---|---|---|
| spawn | x,y,z float | first frame row for seat |
| respawn | x,y,z float | hp <=0 -> hp >0 |
| death | x,y,z float | hp >0 -> hp <=0 |
| frag | x,y,z float, score int | score increase (no attribution/means in schema 1) |
| score_down | x,y,z float, score int | score decrease (suicide proxy) |
| weapon_swap | x,y,z float, from string, to string | weapon id change while alive |
| stall | x,y,z float, duration_ticks int | merged 1s windows, displacement <40u and mean speed <80u/s while alive; proxy, holding position looks the same |

Recorded in schema 2 (host observation, payloads pinned by
tests): weapon_fire, hit (proxy), pickup, powerup_start,
powerup_end, jump, jumppad, teleport, flag_pickup,
flag_capture, flag_return, flag_drop, objective_complete,
teamkill, suicide, score_change, and attributed frag/death
(EV_OBITUARY eventParm=means, other=victim, other2=killer;
derived frag/death/score_down are suppressed for schema 2 so
counts never double). Still reserved: damage_dealt,
damage_taken (exact amounts need a guest hook; not taken),
fall_damage, goal_set, goal_reached, move_blocked,
weapon_choice, chat, target_acquired, target_lost.
Powerups, fire, and attribution are absent from schema 1 and
labeled as such; damage amounts are absent from both and
never invented.

Schema-2 record rows: `bot` rows add `ammo[16]`, `pw[16]`
(powerup expiry ms, flags ride indices 7/8/9), `stats[16]`,
`pers[16]` (score/hits/team/attacker/captures), `ws`
(weapon_state), `ef`, `pm`, `pmf`, `ge`. `ev` rows are
entity EV_* changes (temp entities encode ET_EVENTS+event in
e_type, toggle bits masked) with `parm` (means or item
modelindex), `other`, `other2`, `model`, `weap`, `owner`,
`client`, origin. `item` rows are ET_ITEM state changes
(model/model2/e_flags; origin keys flag items only).
Pickup identity is the bg_itemlist index in parm; the
viewer's ITEMS table mirrors bg_misc.c missionpack layout.

---
## Payload conventions

- **Position**: spatial events carry `x`, `y`, `z` (floats, game
  units, actor origin unless stated). Map markers plot `x,y`;
  height slicing uses `z`.
- **Other actor**: `victim_seat` / `attacker_seat` / `other_seat`
  (int, seat within same run) plus `victim_backend` /
  `attacker_backend` when attribution matters for lib-vs-lib
  accounting. Never names.
- **Spans**: a span event is one row at its start tick with
  `duration_ticks` (int) in payload; where the end is itself
  meaningful (powerup expiry, flag carry) there is also a paired
  end event. Instant events have no duration.
- **Enums are strings** in payload (`"weapon":"railgun"`,
  `"means":"MOD_ROCKET"`), with the numeric id alongside where the
  game code keys on it (`weapon_id`). String enums survive schema
  evolution; ids do not.
- **Provenance honesty**: `derived` rows are inferred from schema-1
  frames and labeled as such in every panel. A derived event that
  later becomes recorded keeps the same type name; only provenance
  and payload completeness change.

### Tiers

- **v1-derived**: derivable today from schema-1 bot rows
  (`tick, c, o, v, a, hp, armor, weap, score` per tick) plus meta
  roster and summary deaths.
- **v2-recorded**: needs the runner to record more. Almost all of
  these are host-observation widening, not guest changes (see
  Determinism below).
- **later**: optional, cognition/chat/team-order depth, or needs
  guest QVM instrumentation.

### Determinism and where hooks live

The runner observes through `harness_tick`
(`harness/match-runner/src/main.rs:838`), purely additive, always
returns the no-fault pair, mutates nothing. The host struct already
carries far more than schema 1 records
(`rust/runtime/src/server_host/engine.rs:511-556`):

- `HarnessPlayer`: origin, velocity, angles, `pm_type`, `pm_flags`,
  `ground_entity`, `weapon`, `weapon_state`, `e_flags`, `stats[16]`
  (health, armor, ...), `persistant[16]` (score, deaths, ...),
  `ammo[16]`, `powerups[16]` (expiry times per powerup).
- `HarnessEntity`: id, `e_type`, origin, trajectory, `other_entity`,
  `model_index`, `event` (the game's `EV_*` event field), `weapon`,
  `powerups`, `owner`.

Schema 1 records a subset per tick and entity snapshots only at
1 Hz (`snap` rows every 20 ticks, currently unconsumed by the
viewer). So the v2 path for most events is: record the full player
row and the entity event field **every tick** in the runner
observer, derive events host-side or at load. No guest QVM change,
no determinism risk, as long as observation stays read-only and the
cvar set is unchanged (cvar count shifts guest cvar handles; the
runner already holds the set identical every run).

Events that genuinely need guest instrumentation (exact damage
amounts, hit attribution inside `G_Damage`, pickup identity inside
`Touch_Item`) are flagged **guest** below. Guest changes are QVM
guest code (`engine/code/game/`), not botlib; they change guest
memory layout and therefore guest hashes and corpus goldens, so
they are a bigger decision than host widening. Prefer host
observation wherever the `EV_*` field or player state already
carries the fact.

The ledger (`engine/code/server/sv_harness.c`) already observes
botlib trap traffic host-side: goal choices (`BOTLIB_AI_CHOOSE_LTG_ITEM`
/ `NBG_ITEM` / `PUSH_GOAL`, goal area/entity/origin), move results
on change (`BOTLIB_AI_MOVE_TO_GOAL`: goal area, travel type,
failure, blocked), and best-fight-weapon choices
(`BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON`). Those are the proven
host-side hooks for cognition events; the runner can adopt the same
observation points.

### Volume (1200-tick, 8-bot match = 60 s)

Frames table: 9,600 rows. Events by class, order of magnitude:
lifecycle ~100 (deaths ~40 in the seed-2027 match, frags ~37);
weapon swaps ~70; pickups ~100-300; powerup spans ~10-30; stalls
~20-80; goal changes ~100-400; chat ~0-30. High-volume combat:
weapon fire ~500-2,500 (machinegun/plasma/lightning dominate;
shotgun is one fire, many pellets), hits and damage instances
~500-3,000. Fire/hit/damage are the only classes that can outgrow
frames; at 100 runs x 12,000 ticks x 16 bots they reach tens of
millions of rows. Implications: record fire/hit/damage in v2 but
aggregate them into per-(run, seat, weapon) counters at load for
summary panels, keep raw rows for swimlane/search drill-down, and
consider per-tick coalescing (one damage row per attacker/victim/
weapon/tick with summed amount) if volume bites. Everything else
is noise next to frames.

## Lifecycle

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `spawn` | `x,y,z`, `spawnpoint` (str\|null) | v1: first alive row per seat. v2: `ClientSpawn` (`g_client.c:1044`) via host state transition | spatial, instant | v1-derived | map markers, spawn heat, time-to-first-action |
| `respawn` | `x,y,z`, `dead_ticks` (int) | v1: hp returns >0 after death (mockup derivation). v2: `ClientRespawn`/`ClientSpawn` (`g_client.c:530,1044`) | spatial, instant | v1-derived | swimlane, respawn timing, spawn camping checks |
| `death` | `x,y,z`, `means` (MOD_* str), `attacker_seat` (int\|null), `attacker_backend` | v1: hp crosses to <=0 (no attribution/means). v2: `EV_OBITUARY`/`EV_DEATH1-3` in entity event field + `player_die` facts (`g_combat.c:434`); exact means/attacker exact only with guest hook in `player_die`/`G_Damage` (`g_combat.c:802`) | spatial, instant | v1-derived (bare) / v2-recorded (attributed) | deaths share, map death markers, means breakdown |
| `frag` | `x,y,z` (victim pos), `victim_seat`, `victim_backend`, `means`, `weapon`, `score_after` (int) | v1: score increments (victim/means unknown; score is frags net of suicides). v2: paired with attributed death | spatial, instant | v1-derived (bare) / v2-recorded | **primary endpoint frag share**, time-to-first-frag, frag markers |
| `suicide` | `x,y,z`, `means` | v1: score decrements. v2: death with attacker==victim or `MOD_SUICIDE`/`MOD_FALLING`/`MOD_LAVA` etc. | spatial, instant | v1-derived (bare) / v2 | score honesty, self-damage behavior (rocket jump cost) |
| `teamkill` | as `frag` + `team` | v2 attributed death, same team (`g_combat.c` team checks, `CheckAlmostCapture` :351) | spatial, instant | v2-recorded | team modes penalty accounting |
| `gib` | `x,y,z`, `attacker_seat` | `EV_GIB_PLAYER`, `GibEntity` (`g_combat.c:237`) via entity event | spatial, instant | later | flavor; corpse gibbing is not behavior |
| `telefrag` | `x,y,z`, `victim_seat` | death with `MOD_TELEFRAG`; `SpotWouldTelefrag` (`g_client.c:81`) | spatial, instant | v2 (as means) | spawn/teleporter behavior |

## Combat

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `weapon_fire` | `x,y,z`, `weapon`, `weapon_id`, `dir` [yaw,pitch] | v2 host: `EV_FIRE_WEAPON` (`bg_public.h:383`) in entity event field, recorded per tick; `FireWeapon` (`g_weapon.c:802`) is the guest origin. Ammo decrement in `ammo[16]` corroborates | spatial, instant, **high volume** | v2-recorded | shot count, accuracy denominator, fire-rate discipline |
| `hit` | `x,y,z` (impact), `victim_seat` (int\|null), `weapon`, `surface` (`flesh`\|`wall`\|`missile`) | v2 host: `EV_BULLET_HIT_FLESH/WALL`, `EV_MISSILE_HIT/MISS`, `EV_RAILTRAIL`, `EV_SHOTGUN` (`bg_public.h:413-421`); `LogAccuracyHit` (`g_weapon.c:736`) is the guest accuracy hook | spatial, instant, **high volume** | v2-recorded | accuracy by weapon (hits/fires), aim quality |
| `damage_dealt` | `victim_seat`, `victim_backend`, `weapon`, `means`, `amount` (int), `armor_absorbed` (int) | exact amounts only in `G_Damage`/`CheckArmor` (`g_combat.c:802,672`) = **guest**. Host proxy: victim hp+armor delta between ticks, attacker unknown | non-spatial (victim pos joinable), instant, **high volume**, coalesce per tick | v2 guest for exact; v1-derived hp-delta proxy (unattributed) | damage share (finer than frag share), weapon effectiveness |
| `damage_taken` | mirror of `damage_dealt` from victim seat, `attacker_seat`, `amount`, `hp_after`, `armor_after` | same as above | instant, high volume | v2 guest / v1 proxy | survivability, damage sparkline (real, not hp-delta proxy) |
| `pain` | `x,y,z`, `hp_after` | `EV_PAIN` (`bg_public.h:423`) entity event | spatial, instant | later | redundant with damage_taken; skip unless damage stays guest-blocked |
| `knockback` | `x,y,z`, `delta_v` [3 floats] | derived: velocity discontinuity in frames not explained by jump/pad | spatial, instant | later-derived | rocket-jump and splash behavior; noisy, low priority |

Accuracy note: shotgun pellets and plasma/lightning streams make
"one fire = one shot" weapon-dependent. Payload carries `weapon`
so accuracy aggregates define shots per weapon honestly
(`weapon_supershotgun_fire` `g_weapon.c:349` fires a pellet pattern
per trigger pull).

## Weapons and items

Item identity enum is `bg_itemlist` (`bg_misc.c:44-923`): armor
(`item_armor_shard/combat/body`), health
(`item_health_small`, `item_health`, `item_health_large`,
`item_health_mega`), weapons (`weapon_gauntlet` ... `weapon_bfg`,
`weapon_grapplinghook`, missionpack `weapon_nailgun`,
`weapon_prox_launcher`, `weapon_chaingun`), ammo (`ammo_shells`,
`ammo_bullets`, `ammo_grenades`, `ammo_cells`, `ammo_lightning`,
`ammo_rockets`, `ammo_slugs`, `ammo_bfg`, `ammo_nails`,
`ammo_mines`, `ammo_belt`), holdables (`holdable_teleporter`,
`holdable_medkit`, `holdable_kamikaze`, `holdable_portal`,
`holdable_invulnerability`), powerups (`item_quad`, `item_enviro`
[battlesuit], `item_haste`, `item_invis`, `item_regen`,
`item_flight`), persistent powerups (`item_scout`, `item_guard`,
`item_doubler`, `item_ammoregen`), team items (`item_redcube`,
`item_bluecube`, flags). Item type enum `IT_*` (`bg_public.h:616-626`):
weapon, ammo, armor, health, powerup, holdable, persistent
powerup, team.

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `weapon_swap` | `from_weapon`, `to_weapon`, `x,y,z` | v1: `weap` field change while alive. v2: `EV_CHANGE_WEAPON` | spatial, instant | v1-derived | swap counts, weapon-holding time, swimlane |
| `weapon_choice` | `weapon` (botlib best fight weapon) | host trap observation `BOTLIB_AI_CHOOSE_BEST_FIGHT_WEAPON` (ledger `sv_harness.c` ObserveBot) | non-spatial, instant | v2-recorded (host) | cognition vs actual swap divergence |
| `pickup` | `x,y,z`, `item` (classname), `item_type` (IT_*), `quantity` (int) | exact identity in `Touch_Item`/`Pickup_*` (`g_items.c:426,49-350`) = guest for certainty. Host: `EV_ITEM_PICKUP`/`EV_GLOBAL_ITEM_PICKUP` (`bg_public.h:378-379`) + entity `model_index` disappearance + ammo/hp/armor delta | spatial, instant | v2-recorded (host, identity via model_index) | item control, pickup rates by type, route quality |
| `pickup_proxy` | `x,y,z`, `kind` (`armor`\|`health`), `amount` | v1: hp jump >=25 or armor jump >=20 while alive (POC derivation, labeled inferred) | spatial, instant | v1-derived | placeholder until v2 pickup; never mix with recorded in one aggregate |
| `powerup_start` | `x,y,z`, `powerup` (PW_*), `expires_tick` | v2 host: `powerups[16]` expiry appears/changes in player row; `Pickup_Powerup` (`g_items.c:49`) guest origin; `EV_POWERUP_QUAD/BATTLESUIT/REGEN` partial | spatial, **span** (`duration_ticks`) | v2-recorded (host) | powerup control, quad-run frags, span bars in swimlane |
| `powerup_end` | `powerup`, `reason` (`expired`\|`death`\|`dropped`) | v2 host: expiry passes or clears on death | non-spatial, instant | v2-recorded | span closure, wasted powerup time |
| `item_respawn` | `x,y,z`, `item` | `EV_ITEM_RESPAWN`/`EV_ITEM_POP`, `RespawnItem` (`g_items.c:350`) | spatial, instant, seat NULL | later | item timing analysis; map-level, not per-bot |
| `drop_item` | `x,y,z`, `item` | `TossClientItems` on death (`g_combat.c:76`), `Use_Item` (`g_items.c:644`) | spatial, instant | later | death drops, holdable use |
| `use_holdable` | `x,y,z`, `item` | `EV_USE_ITEM0-15` (`bg_public.h:385-400`) | spatial, instant | later | teleporter/medkit/kamikaze behavior |
| `no_ammo` | `weapon` | `EV_NOAMMO` (`bg_public.h:381`) | non-spatial, instant | later | dry-fire discipline; cheap if entity events recorded anyway |

Powerup enum `PW_*` (`bg_public.h:273-292`): quad, battlesuit,
haste, invis, regen, flight, redflag, blueflag, neutralflag,
scout, guard, doubler, ammoregen, invulnerability. Flags ride the
powerup array, which is why flag carry is host-visible (below).

## Movement and navigation

Travel-type enum is botlib's AAS vocabulary (`aasfile.h:38-56`):
walk, crouch, barrierjump, jump, ladder, walkoffledge, swim,
waterjump, teleport, elevator, rocketjump, bfgjump, grapplehook,
doublejump, rampjump, strafejump, jumppad, funcbob. Movement
events reuse these names where they describe botlib-planned travel.

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `stall` | `x,y,z`, `duration_ticks`, `mean_speed` | v1-derived: low displacement (<40u) at low speed (<80 u/s) 1 s windows, merged (aggregate.py stuck proxy; mockup derivation). Holding position looks identical; labeled proxy | spatial, **span** | v1-derived | wall-stall clusters on map, stuck seconds distribution |
| `wall_collision` | `x,y,z`, `normal` [3 floats]\|null, `speed_before` | derived: velocity into wall cancels between ticks while move intent persists; exact contact needs pmove guest state | spatial, instant | later-derived | distinguishes stuck-on-geometry from holding; noisy |
| `jump` | `x,y,z` | v2 host: `EV_JUMP` (`bg_public.h:372`) or `ground_entity` clears with upward velocity | spatial, instant | v2-recorded | movement style, jump frequency |
| `rocket_jump` | `x,y,z`, `hp_cost`, `peak_z_gain` | derived: self splash damage + upward velocity spike + weapon rocket; exact intent is botlib travel type rocketjump via move result | spatial, instant | v2-derived (host move observation + frames) | advanced movement parity C vs Rust |
| `teleport` | `from` [x,y,z], `to` [x,y,z] | v1-derived: origin discontinuity >200u alive (runner path code already treats >200u as non-travel). v2: `EV_PLAYER_TELEPORT_IN/OUT` | spatial, instant | v1-derived | route analysis, teleporter use |
| `jumppad` | `x,y,z` | `EV_JUMP_PAD` (`bg_public.h:370`) | spatial, instant | v2-recorded | route analysis |
| `fall_damage` | `x,y,z`, `amount`, `fall_height` | `EV_FALL_SHORT/MEDIUM/FAR`; death means `MOD_FALLING` | spatial, instant | v2-recorded | movement cost |
| `water_enter` / `water_exit` | `x,y,z` | `EV_WATER_TOUCH/LEAVE/UNDER/CLEAR`, `EV_SWIM` (`bg_public.h:358-376`) | spatial, span pair | later | swim routes, drowning (`MOD_WATER`) |
| `goal_set` | `goal_area` (int), `goal_entity` (int), `goal_origin` [x,y,z], `kind` (`long`\|`nearby`\|`push`), `flags` | host trap observation, ledger-proven: `BOTLIB_AI_CHOOSE_LTG_ITEM`/`NBG_ITEM`/`PUSH_GOAL` + `BotGetTopGoal` (`sv_harness.c` GoalLine) | spatial (goal), instant | v2-recorded (host) | goal choice distributions, item targeting parity |
| `goal_reached` | `goal_area`, `travel_ticks` | derived: bot origin enters goal area / pickup of goal item after `goal_set` | spatial, instant | v2-derived | navigation success rate, time-to-goal |
| `goal_abandoned` | `goal_area`, `reason` (`replaced`\|`timeout`\|`death`\|`blocked`) | derived: new `goal_set` supersedes, or death, before reach | non-spatial, instant | v2-derived | thrash detection, goal churn |
| `move_blocked` | `goal_area`, `travel_type`, `failure` (int), `blocked` (int) | host trap observation `BOTLIB_AI_MOVE_TO_GOAL` result on change (ledger ObserveBot) | non-spatial, instant | v2-recorded (host) | navigation failure modes, the botlib-native stuck signal |
| `area_enter` | `area` (int), `x,y,z` | derived host-side: AAS area lookup per tick (viewer already loads AAS areas) | spatial, instant, high volume if per tick | later-derived | route/area dwell; heat map already covers most uses |

## Bot cognition

Cognition state lives in the guest (`ai_*.c` bot_state) and botlib
goal/move/chat state. Host trap observation covers goal/move/weapon
choice (above). Target and chat need either guest state exposure or
inference; flagged honestly.

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `target_acquired` | `target_seat`, `distance`, `x,y,z` | guest `bs->enemy` set (`ai_dmq3.c:2973,3045`); not host-visible today. Proxy: view angles track a visible enemy + fire begins | spatial, instant | later (guest) / proxy derived | reaction time, target selection parity |
| `target_lost` | `target_seat`, `reason` (`death`\|`sight`\|`switch`) | guest `bs->enemy` clear; `enemysight_time`/`enemyvisible_time` fields | non-spatial, instant | later (guest) | combat persistence |
| `chat` | `channel` (`all`\|`team`), `text` or `chat_key` | guest `ai_chat.c` (BotChat_Death/EnterGame/etc.) via `EA_Say`/`EA_SayTeam` (`botlib.h:272-273`) trap traffic host-observable as commands | non-spatial, instant | later (host command observation) | flavor, team coordination presence; text volume/privacy trivial in bot matches |
| `team_order` | `order`, `target_seat`\|null | guest `ai_team.c`, `ai_cmd.c`/`ai_vcmd.c` voice commands; `EV_TAUNT_*` (`bg_public.h:449-455`) host-visible subset | non-spatial, instant | later | CTF/team coordination |
| `taunt` | `kind` | `EV_TAUNT*` entity event | spatial, instant | later | flavor only |

## Match and team

Gametype enum `GT_*` (`bg_public.h:103-114`): FFA, tournament,
single player, team, CTF, 1FCTF, obelisk, harvester.

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `match_start` | `map`, `gametype`, `seed` | runner meta line; `InitGame` (`g_main.c:444`) | match-level, instant, seat NULL | v1 (meta) | run registry, slicing |
| `match_end` | `reason` (`ticks`\|`fraglimit`\|`timelimit`), `scores` | runner summary; `LogExit`/`ExitLevel` (`g_main.c:1043,1145`) guest-side | match-level, instant | v1 (summary) | verdict packaging |
| `score_change` | `delta` (int), `score_after`, `reason` (`frag`\|`suicide`\|`capture`\|`team`) | v1: score field delta. `AddScore`/`ScorePlum` (`g_combat.c:33,52`), `EV_SCOREPLUM` | non-spatial, instant | v1-derived | score timeline; frag/suicide are specializations |
| `flag_pickup` | `x,y,z`, `flag_team` | host: `powerups[PW_REDFLAG/BLUEFLAG]` appears; guest `Team_TouchEnemyFlag` (`g_team.c:798`) | spatial, **span** (carry) | v2-recorded (host) | CTF objective play |
| `flag_capture` | `x,y,z`, `flag_team`, `carry_ticks` | host: flag powerup clears + team score; guest `Team_TouchOurFlag` capture path (`g_team.c:681-748`) | spatial, instant | v2-recorded (host) | CTF scoring, capture rate by backend |
| `flag_return` | `x,y,z`, `flag_team`, `by_seat`\|null (timeout) | `Team_ReturnFlag`/`Team_TouchOurFlag` (`g_team.c:627,681`); host: dropped flag entity vanishes | spatial, instant | v2-recorded | defense quality |
| `flag_drop` | `x,y,z`, `flag_team`, `reason` (`death`\|`voluntary`) | `Team_SetFlagStatus(FLAG_DROPPED)` (`g_team.c:185,230-236`); host: carrier death with flag | spatial, instant | v2-recorded | carrier survival |
| `almost_capture` / `almost_scored` | `x,y,z` | `CheckAlmostCapture`/`CheckAlmostScored` (`g_combat.c:351,401`) guest | spatial, instant | later (guest) | near-miss defense kills; niche |
| `obelisk_damage` / `cube_pickup` | `x,y,z`, `team` | obelisk/harvester modes (`EV_OBELISK*`, `item_redcube/bluecube`, `TossClientCubes` `g_combat.c:138`) | spatial, instant | later | only if those gametypes enter the sweep matrix |

## System

| type | payload | source | spatial/span | tier | feeds |
|---|---|---|---|---|---|
| `bot_connect` | `name`, `skill`, `backend`, `team` | runner roster/meta; `ClientConnect` (`g_client.c:890`) | match-level per seat, instant | v1 (meta) | registry, lib assignment audit |
| `bot_disconnect` | `reason` | `ClientDisconnect` (`g_client.c:1258`); runner knows roster teardown | instant | v1-derived (match end) | completeness checks |
| `lib_assignment` | `backend`, `slot_seed` | runner `--lib-assignment` recorded in meta roster (`lib` field) | instant | v1 (meta) | mixed-lib slot randomization audit; the assignment is data, not inference |
| `warmup_end` | — | guest level state (`level.warmupTime`, `g_main.c`) | match-level, instant | later | aligns tick 0 semantics if warmup enters records |

## Means of death enum (`MOD_*`, `bg_public.h:578-608`)

`MOD_UNKNOWN, MOD_SHOTGUN, MOD_GAUNTLET, MOD_MACHINEGUN,
MOD_GRENADE, MOD_GRENADE_SPLASH, MOD_ROCKET, MOD_ROCKET_SPLASH,
MOD_PLASMA, MOD_PLASMA_SPLASH, MOD_RAILGUN, MOD_LIGHTNING,
MOD_BFG, MOD_BFG_SPLASH, MOD_WATER, MOD_SLIME, MOD_LAVA,
MOD_CRUSH, MOD_TELEFRAG, MOD_FALLING, MOD_SUICIDE,
MOD_TARGET_LASER, MOD_TRIGGER_HURT, MOD_NAIL, MOD_CHAINGUN,
MOD_PROXIMITY_MINE, MOD_KAMIKAZE, MOD_JUICED, MOD_GRAPPLE`.
Payload `means` carries the string; splash variants distinguish
direct hits from splash, which matters for rocket/plasma aim
quality. Environment means (water/slime/lava/crush/falling/
trigger_hurt) separate navigation deaths from combat deaths.

## Weapon enum (`WP_*`, `bg_public.h:310-328`)

`none, gauntlet, machinegun, shotgun, grenade_launcher,
rocket_launcher, lightning, railgun, plasmagun, bfg,
grappling_hook, nailgun, prox_launcher, chaingun`. Schema-1 `weap`
ids map through `WEAPONS` in `harness/match-viewer/aggregate.py:27`
(none, gauntlet, machinegun, shotgun, grenade, rocket, lightning,
railgun, plasma, bfg, grapple for the base set). Payload uses the
string plus `weapon_id`.

## What v2 recording must add (summary)

Host-observation widening in the runner, no guest change:
full player row per tick (ammo, powerups expiries, stats,
persistant, weapon_state, e_flags, ground_entity, pm_flags) and
entity rows per tick (event field, model_index, weapon, owner,
other_entity), plus botlib trap observation for goal/move/weapon
choice following the ledger's ObserveBot pattern, plus BSP
checksum in meta. That unlocks every v2-recorded row above except
exact damage amounts and exact pickup/frag attribution certainty,
which need guest hooks in `G_Damage` (`g_combat.c:802`),
`player_die` (`g_combat.c:434`), and `Touch_Item`
(`g_items.c:426`) and therefore a corpus/guest-hash decision.
Derived rows keep provenance labels until their recorded
replacements land, and aggregates never mix provenances silently.
