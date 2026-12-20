# Coverage: what the gate exercises

Two numbers, never to be mixed up:

- **Demo-measured percent eliminated** (79.216% at `a7f72c1`): of the
  instructions the all-C engine executes *while it plays one seeded demo*, the
  share that no longer runs in C. A demo has no server, no bots, no
  prediction, and hardly any menu. It says nothing about those.
- **Corpus coverage** (this file): which behaviors some check observes at all.
  It is a table, not a percentage. Nobody has measured what share of the game
  it is, so do not quote one.

**79.216% does not mean that 79% of the game is done.**

`UNKNOWN` means that no check exercises the behavior: it may work or be broken,
and the gate would not tell. **It does not mean dead code.** Absence from the
demo profile is never a reason to drop or skip something.

Status:

- **COMPARED**: output compared with the C implementation, or with a match
  recorded before the change.
- **REPEATED**: runs, and two runs of the same build must agree. Finds
  nondeterminism, not a bug that is in both runs.
- **PARTIAL**: some of it, as the row says.
- **UNKNOWN**: not exercised.

Oracle names are directories in `harness/oracles/`. "Demo" is the seeded
playback compare in the gate (`demo088-test1`).

## Simulation: server, game, bots

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Bot match, free for all, `aggressor`, 4 bots of skill 2 to 5, one seed | COMPARED with `golden.json` | `bot-match` | Other seeds, skills 1 and 5+, more bots |
| Bot match on other maps | UNKNOWN | | `oa_shouse` is in the pack with its `.aas`, but no match is played on it |
| Team modes, CTF, flags, tournament, OpenArena's own modes | UNKNOWN | | The pack has no CTF map |
| Server tick and order: bots, usercmds, `GAME_RUN_FRAME`, snapshots | COMPARED | `bot-match` (one tick per frame), `qvm-traps` game | Several ticks per frame, `sv_fps` other than 20, time wrap, dedicated server |
| Reentrancy: `BOTLIB_USER_COMMAND` calls the game inside a trap | COMPARED | `bot-match`, `qvm-traps` game | `EXEC_NOW` console commands from the game |
| Entity linking, area queries, traces against entities | PARTIAL | `bot-match`, only through their effect on the match | No query corpus as `collision` has for the world |
| Snapshot selection: visibility, rate, delta base | PARTIAL | `bot-match`: hash of every packet to the one local client | Several remote clients, `rate`, `sv_maxRate`, portals |
| Botlib goals, AAS travel, weapon choice | COMPARED (through the match), REPEATED (each choice) | `bot-match` | Swimming, ladders, jump pads, rocket jumps, elevators, team goals |
| Botlib chat | PARTIAL | `bot-match`: bots comment on kills, seen only through trap hashes and guest memory | Replies, synonyms, matching |
| Map restart | REPEATED | `qvm-traps` game | Restart in the middle of a fight |
| Map change, intermission, vote, kick, reconnect, spectator follow | UNKNOWN | | |
| Server browser replies, challenges, downloads, bans, rcon | UNKNOWN | | |

## Items, weapons, movement

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Machine gun, shotgun, grenade and rocket launcher, lightning gun, railgun, plasma gun | PARTIAL | `bot-match`: held by a player in the recorded match | Each shot of each weapon on its own |
| Gauntlet, BFG, grapple, the Team Arena weapons | UNKNOWN | | |
| Health, armor, ammo, weapon pickup and respawn | PARTIAL | `bot-match` | |
| Powerups, holdable items | UNKNOWN | | No player carried one in the recorded match |
| Walking, falling off ledges, death, respawn | COMPARED | `bot-match` | |
| Teleporters | PARTIAL | `aggressor` has four; use is not asserted | Projectiles and bots in them |
| Jump pads, doors, platforms, trains | UNKNOWN | | Not on `aggressor` |
| Bobbing platforms, lava | PARTIAL | Demo (what the demo's player saw) | Server side: `oa_shouse` has both |
| Water, slime, ladders, drowning | UNKNOWN | | Not on either map |

## Client and network

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Snapshot and usercmd coding | COMPARED | `snapshot-codec`, demo, `bot-match` | |
| Scripted input to usercmd to server | COMPARED | `bot-match` (key commands) | Mouse, joystick, touch, key bindings |
| Client prediction | PARTIAL, REPEATED | `bot-match`: view of every frame, cgame memory every second | A prediction miss; the predicted state by field |
| Loopback without loss | REPEATED | `bot-match` | |
| Loss, latency, reordering, duplicates, rate limits | UNKNOWN | | One lost packet is a negative test in `bot-match`, not a convergence test |
| Fragments, reliable command overflow, timeouts | UNKNOWN | | |
| Demo recording, seeking, other protocol versions | UNKNOWN | | Playback: demo |
| Pure servers | PARTIAL | `pk3-files` (the file rules) | A client refused by a pure server |
| VoIP, Mumble, AVI capture | UNKNOWN | | Ported in phase 8.3, not dropped |

## Menus, settings, media

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Main menu and two submenus, keyboard | REPEATED | `qvm-traps` ui, smoke (menu picture) | Every other menu, mouse, server list, in-game menu |
| HUD, scoreboard, console | PARTIAL | Demo (HUD) | Scoreboard, console drawing and editing |
| Cvars: save and load, flags, latching, cheats, `vstr`, binds | UNKNOWN | | |
| Cinematics (`.roq`), in menus and on walls | UNKNOWN | | The pack has none |
| Sound: mixing, position, streaming, WAV | COMPARED | `sound` | Through the product's own output device |
| Sound: which, when, where from | COMPARED | Demo, REPEATED in `bot-match` | Sounds that are not in the pack have no name in the ledger |
| Ogg and Opus music | UNKNOWN | | |

## Renderer

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| World, player and weapon models, sky, lightmaps | PARTIAL | Demo screenshots, ten views of one map | Angles and maps the demo does not show |
| Material scripts, marks, light grid, tags and bounds, picture files | COMPARED | `material-scripts`, `impact-marks`, `light-grid`, `model-tags`, `image-files` | Values and lookups, not drawing |
| Fog, portals, mirrors, flares, `deformVertexes`, terrain | UNKNOWN | | Neither map has fog |
| Effects: explosions, beams, sprites, trails, powerup shells | PARTIAL | Demo screenshots where one is in view; `bot-match` counts and hashes what is submitted | What is drawn for each |
| IQM and MDR models, skeletal animation | UNKNOWN | | |
| HDR, shadows, normal and specular maps, SSAO | UNKNOWN | | Turned off in all checks |
| Resize, `vid_restart`, lost context | UNKNOWN | | |

## Engine services

| Behavior | Status | Exercised by |
|---|---|---|
| QVM opcodes, runtime, trap table | COMPARED | `qvm-opcodes`, `qvm-runtime`, `qvm-traps` |
| pk3 files and search order | COMPARED | `pk3-files` |
| World collision and visibility | COMPARED | `collision` |
| Virtual clock and guest seeds | REPEATED | `virtual-clock` |
| Journal, autoupdater, mods menu, `cdkey` | UNKNOWN | |

## What a live match can record now

| State | Now | Why not more |
|---|---|---|
| Server entities and players | Fields once a second, hash of all fields every tick | |
| Guest memory, game and cgame | Hash once a second | Holds everything the guests know, cooldowns and AI nodes included, but does not say which value differs. The cgame hash also covers the name of the graphics driver, so compare it on one machine only |
| Usercmds, bots included | Every one, all fields | |
| Bot goals, travel type, weapon choice | Each choice, at the trap where the game receives it | Botlib's own memory (fuzzy weights, avoid lists, routing caches) is C heap with no stable layout; it is only seen through its choices |
| AAS routes | Travel type and goal area | The chosen reachability is internal to `be_ai_move.c` |
| Trap calls | Count and hash per tick, game and cgame | A match makes about 4.6 million calls, too many to write out. `qvm-traps` writes full transcripts of short runs |
| Packets | Count, bytes and hash per tick, both directions | Loopback delivers at once: there is no schedule to record until a check can delay or drop packets |
| Client prediction | The view the cgame renders, each frame | The predicted player state is inside the cgame at no known address |
| Sounds and scenes | Sound starts by name; number and hash of submitted models; view | Pixels are the demo's job |

## Next corpus slices, in order

1. **Renderer scenes.** Fixed cameras over both maps, plus generated maps for
   fog, portals, sky, deforms and each effect. Phase 6 ends in one cutover, and
   ten demo pictures are not enough to judge it. Before 6.6 is called done.
2. **Network schedule.** Delay, drop, reorder and duplicate loopback packets by
   a seeded schedule, and require that the client converges. The engine's
   `cl_packetdelay`, `sv_packetdelay` and `net_dropsim` do not touch loopback;
   the hook in `NET_SendPacket` is the place. Before 7.2, with prediction misses.
3. **More matches.** `oa_shouse` (lava, bobbing platforms), more seeds and
   skills, then a CTF map in the pack for team modes. Before 7.1.
4. **Server lifecycle.** Map change, restart, kick, vote, intermission,
   several clients, several ticks per frame. Before 7.1.
5. **Weapons, items, movement.** Scripted: each weapon, powerup and holdable
   with cheats on, and maps with pads, water, ladders and doors.
6. **Menus and settings.** All menus with keyboard and mouse, and a
   configuration written, read and compared. Before 8.1.
7. **Cinematics**, from a generated `.roq`. Before 8.1.
8. **Bot statistics.** Many seeds, so that a redesigned botlib can be judged by
   how well it plays. Needed for 8.2, where no single match can be the same.

An attempt that adds a check updates this file in the same commit.
