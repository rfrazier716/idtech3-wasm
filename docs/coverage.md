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

Check names are directories in `harness/checks/`. "Demo" is the seeded
playback compare in the gate (`demo088-test1`).

## Simulation: server, game, bots

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Bot match, free for all, `aggressor`, 4 bots of skill 2 to 5, seed 1337 | COMPARED with `golden.json` | `bot-match` | |
| Bot match, free for all, `aggressor`, seed 4242, skills 1 and 5 (two each) | COMPARED with `golden-aggressor-4242.json` | `bot-match-maps` (1,200 ticks) | More bots, skills above 5, many seeds (corpus slice 7) |
| Bot match on other maps | COMPARED with `golden-shouse.json` | `bot-match-maps`: `oa_shouse`, seed 1337, skills 1, 2, 4, 5, 1,200 ticks | Maps not in the harness pack |
| Capture the Flag (CTF, `g_gametype 4`) on `ps37ctf2`, 6 bots + scripted player, seed 1337 | COMPARED with `golden-ctf.json` | `ctf-match` (4,800 ticks): team assignment (`PERS_TEAM`), flag bases, carried `PW_REDFLAG`/`PW_BLUEFLAG`, dropped flags, carrier frags, touch and timeout returns, capture scoring (`PERS_CAPTURES`), `CS_SCORES1`/`CS_SCORES2` and `CS_FLAGSTATUS` dumps | Blue-team capture (`CS_SCORES2 > 0`), `capturelimit` end, other CTF maps and seeds |
| Other team modes, tournament, OpenArena's own modes | UNKNOWN | | TDM (`g_gametype 3`), tournament 1v1 (`g_gametype 1`), Team Arena modes (1-Flag CTF, Overload, Harvester), OpenArena modes (Elimination, CTF Elimination, LMS, Domination) |
| Server tick and order: bots, usercmds, `GAME_RUN_FRAME`, snapshots | COMPARED | `bot-match` (one tick per frame), `server-lifecycle` `tick30` (`sv_fps 30`, `dt=33` ms, 135 one-tick and 142 two-tick frames, `sv.timeResidual` carry), `qvm-traps` game | Time wrap, dedicated server, 3+ ticks per frame |
| Reentrancy: `BOTLIB_USER_COMMAND` calls the game inside a trap | COMPARED | `bot-match`, `qvm-traps` game | `EXEC_NOW` console commands from the game |
| Entity linking, area queries, traces against entities | PARTIAL | `bot-match`, only through their effect on the match | No query corpus as `collision` has for the world |
| Game line of sight (`trap_InPVS`, `trap_InPVSIgnorePortals`, botlib `inPVS`) | PARTIAL | `ctf-match` (`g_team.c` frag bonuses and locations), bot matches (botlib), only through their effect on the match; `server::vantage` unit tests for the solid-leaf row quirks, doors, `cm_noAreas`, unvised maps | No query corpus against `SV_inPVS` on a real map |
| Configstrings: `cs`/`bcs0`/`bcs1`/`bcs2` commands, entries owed to a `CS_PRIMED` client, gamestate entries, `trap_GetConfigstring` | PARTIAL | `server-lifecycle`, `ctf-match` (`CS_SCORES*`, `CS_FLAGSTATUS`, warmup, vote strings), `network-schedule` (hash of server entries against the client's); `server::bulletin` unit tests for the 999/1000-byte piece boundaries, owed entries across a level wipe and slot reuse, `SVF_NOSERVERINFO` | An entry long enough for `bcs*` on a real server, a client that hides server info |
| Snapshot selection: visibility, rate, delta base | PARTIAL | `bot-match`: hash of every packet to the one local client; `remote-clients` (M5.3): four remote clients parse snapshots (player delta, areamask, entity terminator; no linked guest entities) and `rate`/`snaps` shape cadence (20/5/9/20 over twenty 50 ms frames) | Entity-delta selection for remote clients, `sv_maxRate`, portals |
| Botlib goals, AAS travel, weapon choice | COMPARED (through the match), REPEATED (each choice) | `bot-match`, `bot-match-maps` (two maps, skills 1 to 5), `ctf-match` (`ps37ctf2` CTF flag goals) | Swimming, ladders, jump pads, rocket jumps, elevators, non-CTF team goals and human team orders |
| Botlib chat | PARTIAL | `bot-match`: bots comment on kills, seen only through trap hashes and guest memory | Replies, synonyms, matching |
| Map restart | COMPARED with `golden-lifecycle.json` | `server-lifecycle` (mid-match `map_restart 0` at tick 347 after combat: `+450` ms jump, scores/deaths `2/4 -> 0/0`, all 5 clients stay `CS_ACTIVE`, combat resumes), `qvm-traps` game | Delayed `map_restart <seconds>` (`sv.restartTime` countdown) |
| Map change (mid-session) | COMPARED with `golden-lifecycle.json` | `server-lifecycle`: `aggressor` -> `oa_shouse` via `ExitLevel`/`nextmap` at tick 667 (`sv.time` resets to `450` ms, all 5 clients carry over, 5 moving platforms appear, scores/deaths reset, combat resumes) ; what `map`/`devmap`/`spmap`/`spdevmap` ask for (cheats, `killBots`, single player, back to free-for-all; `orders.rs`, `SV_Map_f`) compared against the C body by `harness/checks/map-orders` | A `devmap`/`spmap` level actually spawned in a session, maps not in the harness pack |
| Intermission | COMPARED with `golden-lifecycle.json` | `server-lifecycle`: `fraglimit 2` -> `PM_INTERMISSION` (`pmType == 5`) on all 5 players across snaps 580..660, `+attack` latches `readyToExit` -> `ExitLevel()` | Timelimit exit, sudden death tiebreaker, unready 10 s timeout |
| Kick | COMPARED with `golden-lifecycle.json` | `server-lifecycle`: direct `kick Angelyss` (`c=1` leaves snapshots and stops usercmds at tick 770) and vote-executed `clientkick 2`; `kicks`, `kicknum` and `bannum` (banUser, banClient host refusal) checks compare `server::kick` with the C bodies | `kick all`, `kick allbots`, kicking a remote human client |
| Vote | PARTIAL, COMPARED with `golden-lifecycle.json` | `server-lifecycle`: `callvote kick Beret` -> `Vote passed.` -> 3 s delay -> `EXEC_APPEND` `clientkick 2` drops `c=2` at tick 862 | Rejected/timed-out votes, multi-human vote tallies (`vote yes`/`vote no` with >1 human), `callvote map` / `g_gametype` / team votes |
| Spectator follow | COMPARED with `golden-lifecycle.json` | `server-lifecycle`: `team spectator` + `follow 4` (`PMF_FOLLOW` set and origin matches moving bot 4 across snaps 220..320), `team free` rejoin after 5 s cooldown at snap 340 | Free-flying spectator movement, `follownext`/`followprev`, target disconnect while following |
| Reconnect | PARTIAL | `remote-clients` (M5.3): a timed-out remote scripted client challenges, connects, takes gamestate, and reaches active again from the same endpoint | Rust client beside product disconnect/reconnect/timeout unit+host tests (M6.1); a real client process against a separate server process (`CL_Disconnect_f`/`CL_Connect_f` in the single-process listen server still shut the server down) |
| Server browser replies, challenges, downloads, bans, rcon | COMPARED by provisional checks (the corpus sends none of it) | The connectionless path as one owner (`lobby.rs`: routing, flood and outbound buckets, browser replies `listing.rs`, challenges `challenges.rs`, the authorize path, connect judgment up to `newcl = &temp`, rcon judgment; in the product since M2.3; since the M3.13 deletion it runs inside `runtime::ServerHost`, the binder decision-helper module is gone) against the `IDT3_C_*` reference arms of `sv_main.c`/`sv_client.c` by `harness/checks/connectionless` (crates-native; it replaced `packet-routing`, `flood-book` and `remote-console`); the connect test's ban judgment (`SV_IsBanned`) by `harness/checks/connectionless` (since M2.4b it reads the lobby's owned list: the driver seeds it with `flushbans` and a saved file, so its subnets are valid for their family); pure-client verification (`purity.rs`, `SV_VerifyPaks_f`) against the C body by `harness/checks/pure-clients` (corpus runs `sv_pure 0`); download permission and refusal wording (`download.rs`, `SV_WriteDownloadToClient`) by `harness/checks/download-requests`; ban commands (`lobby.rs` `Lobby::bans`, the rules in `bans.rs`, `SV_AddBanToList`, `SV_DelBanFromList`, `SV_GetPlayerByNum` for `banaddr <clientnum>`) by `harness/checks/ban-list` (crates-native since M2.4a, over `Lobby::bans`, no binder); the ban file (`banfile.rs`, `Lobby::read_bans`, `SV_RehashBans_f`, `SV_WriteBans`) by `harness/checks/ban-file`; `listbans` (`banfile.rs` `listing`, `SV_ListBans_f`) by `harness/checks/ban-listing`; in the product since M2.4b (operator commands in the Rust host since M3.9b/M3.13; the `SV_BanOrder`/`idt3_rs_sv_lobby_bans` crossing is deleted); which seat an operator names (`seats.rs`, `SV_GetPlayerByHandle`, `SV_GetPlayerByNum`) by `harness/checks/seat-lookup`. **Divergence ledger (accepted or unobserved, one list):** (E9, accepted, M2.3) one `Sys_Milliseconds()` read per packet (`Clock { ms, server_time }`), where C reads it up to three times (flood lookup, flood charge, outbound or rcon bucket); visible only if the millisecond clock ticks inside one packet's handling, which C does not pin and the frame-stepped harness clock does not produce; (D1, accepted, M2.4a) a rehash line whose address does not read leaves an `NA_BAD` slot, which C lists, saves and prints in `bandel` as whatever `NET_AdrToString`'s static buffer last held (process state); Rust spells it as the empty string (the ban checks' `NET_AdrToString` stub already gives `""`), and the slot never matches a connect in either; (unreachable, M2.1) no-network senders and the challenge book: C prints `NET_CompareBaseAdr: bad address type` per stored entry of the sender's own kind, Rust prints nothing; (unreachable, M2.1b) an `NA_BAD` sender of `ipAuthorize` while the authorize address is unresolved: C complains, Rust is silent (both rest on sockets delivering only IPv4, IPv6 and loopback, verified in the M2 audit; the 7.2 transport must keep that); (unreachable, M2.4b) `SV_WriteBans` cut each saved line at 127 bytes, the Rust writer does not (an address text is at most 47 bytes); (retired at M3.13 with the binder lobby module) a ban answer that did not fit the host storage (`IDT3_BANS_ARENA`) left the list changed and printed one error C never printed; the arena crossing is gone, so the shape cannot occur; (unobserved, M2.3) the 1023-byte cut of an rcon command, and the C that performs an answer, are not observed by `connectionless` (its Rust arm is the host, `Cmd_ExecuteString` is stubbed); worth a check when the console moves (M3.9) | No session queries or connects remotely, so no corpus scenario observes any of this; the C that performs the answers and the rcon command's 1023-byte cut (above); the C that reads and writes `sv_banFile` |

## Items, weapons, movement

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Machine gun, shotgun, grenade and rocket launcher, lightning gun, railgun, plasma gun | PARTIAL | `bot-match`: held by a player in the recorded match | Each shot of each weapon on its own |
| Server host carried divergences (audit punch 3, M4.2) | PARTIAL | Recorded, not exercised by the corpus, not confirmed harmless; table with catching scenarios in the M4.2 progress entry | M6.1: client-redirect dead scaffolding deleted with producer evidence (seat output rides server commands) and packet-external pak facts corrected to BASEGAME/NUM_ID_PAKS + BASETA/NUM_TA_PAKS; PakChecksums referenced-names field fixed; heartbeat master name, send_queued download lines/rate corrections, fs_read negative count, and predict-fault loopback check fixed 2026-12-24 on punch3-fixes; status address column fixed in M4.3 prep |
| Gauntlet, BFG, grapple, the Team Arena weapons | UNKNOWN | | |
| Health, armor, ammo, weapon pickup and respawn | PARTIAL | `bot-match` | |
| Powerups, holdable items | UNKNOWN | | No player carried one in the recorded match |
| Walking, falling off ledges, death, respawn | COMPARED | `bot-match`, `bot-match-maps` | |
| Teleporters | PARTIAL | `aggressor` has four; use is not asserted | Projectiles and bots in them |
| Jump pads, doors, platforms, trains | UNKNOWN | | Not on `aggressor` |
| Bobbing platforms, lava | PARTIAL | Demo (what the demo's player saw); `bot-match-maps` `shouse`: 5 platforms move (entity origins), 4 lava deaths (obituaries) | All lava deaths are the scripted local player, no bot; nobody is seen standing on a platform in the once-a-second snapshots; bots never choose jump pad or `func_bobbing` travel |
| Water, slime, ladders, drowning | UNKNOWN | | Not on either map |

## Client and network

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Snapshot and usercmd coding | COMPARED | `snapshot-codec`, demo, `bot-match` | |
| Scripted input to usercmd to server | COMPARED | `bot-match` (key commands); M6.3 client tests: scripted binding/mouse packet decoded byte-level + deterministic rerun, partial-frame, packetdup/maxpackets, joystick, cbot injection; M7.2 default build bot-status smoke route (scripted player commands through the Rust client) | Touch |
| Cbot intent to usercmd to server (slices 1a/1b/3, default off) | PARTIAL | `cbot-match`: steering/combat usercmds at the server with scripted keys present (distance, places, shots in view, weapon switches), AAS navigation load/areas/arrivals, determinism re-run, second seed, default-off leg scripted, still/blind/inject/no-nav faults each fail their named assertion, oa_shouse AAS-vs-no-nav area coverage at least 1.5x | Team games (snapshot carries no teammate marker cbot may read); aggressor coverage ratio is 1.31x, below 1.5x on that small map |
| Client prediction | PARTIAL, REPEATED | `bot-match`: view of every frame, cgame memory every second; `network-schedule`: prediction misses during impairment (`cg_showmiss 1`) and zero after queue drain; M6.4 Rust cgame host beside product: snapshot/usercmd trap access, first-snapshot/cgame-time, server-command delivery, trap-order transcript, nested CG_UPDATESCREEN QVM activation (runtime tests); M7.1/M7.2 flipped/default product corpus S1-S7 and bot-status smoke; `cbot-match --correction`: correction distribution from instrumented vendored cgame (slice 2b) | The predicted state by field |
| Loopback without loss | REPEATED | `bot-match` | |
| Loss, latency, reordering, duplicates (loopback) | COMPARED (vs server at `snapTime` and lossless ref), REPEATED | `network-schedule`: seeded schedule in both directions, post-settle convergence, 6 hook faults | Other seeds/schedules, UDP/WebRTC transport |
| Rate limits | PARTIAL | `remote-clients` (M5.3): `rate 1000` vs `rate 25000` and `snaps 5` vs `snaps 20` shape snapshot cadence observably under virtual clock | `sv_maxRate`/`sv_minRate` clamping, LAN force-rate |
| Fragments, reliable command overflow, timeouts | PARTIAL | `remote-clients` (M5.3): fragmented gamestate under drop/reorder/duplicate assembles only complete and in sequence (missed fragment delivers nothing, resend recovers); 65th unacknowledged reliable server command prints pending list and drops the seat; silent client times out under virtual clock with broadcast wording | Fragments during corpus impairment (`network-schedule` still sees none during impairment), client-to-server fragments |
| Demo recording, seeking, other protocol versions | PARTIAL (protocol 67/66 demo walk does not replicate C's hang, accepted divergence) | M6.2 Rust client beside product: record gamestate synthesis + seq/len framing, playback parse, truncated/oversize wording, timedemo counters/summary unit tests; all 10 pack demos replayed through `ClientCore::feed_demo` (`rust/client/examples/demo_replay.rs`, GCP 2026-12-24): 11,758 messages, 11,748 snapshots matching the snapshot-codec C-driver total over the same demos, 197 server commands, zero errors, final snapshot valid per demo; demo playback ledger via corpus S1; M6.6 assembled-client check: demo record/playback through full ClientHost with final-state hash match on in-memory and UDP transports, real pack-demo hash ledger printed (Rust-derived, not goldens) | Seeking; other protocol versions in the product; recording through the product host |
| Pure servers | PARTIAL | `pk3-files` (the file rules); `remote-clients` (M5.3): honest `cp` accepted, wrong-checksum client dropped with `Unpure Client...` disconnect and broadcast; M6.6 assembled-client: pure refusal and packet-external base/mission pak refusal through full Rust ClientHost against Rust ServerHost on in-memory and UDP transports | Pure refusal through the product client host end-to-end (staged missing-pak server unrun, M7.2 limitation); packet-external C-shim execution (binder baseoa game-dir substitution named in progress) |
| Client connection/session: challenge, connect, gamestate, reliable commands, disconnect, timeout (Rust client, only product client since M7.3) | PARTIAL | `remote-clients` (M5.3 N-client/dedicated-mode harness: scripted remote clients against the Rust server host, reconnect after timeout); `assembled-client` (M6.6: full Rust ClientHost against Rust ServerHost on in-memory and UDP transports); `connectionless` (server-side routing/challenge/rcon/ban judgment vs C reference arms); corpus S1-S7 on the product build | A staged product server end-to-end (missing-pak download and browser-cache roundtrip unrun, M7.3 punch); real internet servers |
| Client downloads: missing-pak request, download permission/refusal, temp-file legs | PARTIAL | `download-requests` (server-side permission and refusal wording vs C body); `assembled-client` download legs through the full Rust client/server hosts; M6 client download unit/host tests | Staged missing-pak download against a staged product server, and the browser-cache save/load roundtrip, both unrun end-to-end (M7.3 punch) |
| Server browser: local/global/favorite lists, info replies, cache seed | PARTIAL | `connectionless` (browser reply judgment vs C arms); M6 Rust client browser-state unit/host tests; retained `cl_ui.c` reads browser state through the client-host service | The browser UI itself in a session; master-server reachability from the browser build |
| VoIP, Mumble, AVI capture | UNKNOWN | | Retained C adapters (`cl_retained.c` 8.3 VoIP/Mumble, `cl_avi.c` 8.4); ported in those phases, not dropped |

## Menus, settings, media

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| Main menu and two submenus, keyboard | REPEATED | `qvm-traps` ui, smoke (menu picture) | Every other menu, mouse, server list, in-game menu |
| HUD, scoreboard, console | PARTIAL | Demo (HUD); M6.4 screen-field order tests; M6.5 frame/lifecycle order tests (menu tail, listen server leg, map change, restart, error drop, cinematic send gate); M7.2 default-build menu/map/bot-scoreboard/status-console/demo screenshots inspected (harness/out/m72/) | Console drawing and editing |
| Cvars: save and load, flags, latching, cheats, `vstr`, binds | UNKNOWN | | |
| Cinematics (`.roq`), in menus and on walls | UNKNOWN | | The pack has none |
| Sound: mixing, position, streaming, WAV | COMPARED | `sound` | Through the product's own output device |
| Sound: which, when, where from | COMPARED | Demo, REPEATED in `bot-match` | Sounds that are not in the pack have no name in the ledger |
| Ogg and Opus music | UNKNOWN | | |

## Renderer

| Behavior | Status | Exercised by | Not exercised |
|---|---|---|---|
| World, curves, sky, lightmaps, vertex light | COMPARED | `renderer-scenes`: ten cameras in each pack map and a generated map; demo screenshots | Other maps; `r_vertexLight`, the sun, `r_fastsky` |
| Player, weapon and item models (MD3): tags, skins, animation, levels of detail, view weapon, model without a world | COMPARED | `renderer-scenes` | The player's real skin: the pack has no picture of it, and then the body is invisible. Bodies in demo screenshots are not evidence |
| Which map surfaces a view draws (PVS, area mask, frustum, face culling, light and shadow bits), doors and platforms | COMPARED | `world-visibility`, `door-visibility`: surface lists and bits against `tr_world.c` on the pack maps | Door placements that reach the eye-space face test, far plane and `r_nocurves` (`door-visibility` faults 1, 2, 3, 6, 8 not caught) |
| Which dynamic lights reach a door or platform, and where lights are in a moved body's space | COMPARED | `door-lights`: 100,000 random doors and lights against `tr_light.c` | What the back end draws with the places: pictures only (`renderer-scenes`) |
| Material scripts, marks, light grid, tags and bounds, picture files | COMPARED | `material-scripts`, `impact-marks`, `light-grid`, `model-tags`, `image-files` | Values and lookups, not drawing |
| Material definitions: every command, its values and defaults, what a mistake leaves behind, warnings, draw order, requested pictures | COMPARED, but **not in the product**: the Rust parser is not linked, the game uses C | `material-parse`: pack definitions, generated ones, 12 console variables | The product's own path, until the cutover. Drawing: next row |
| Merging stages for GLSL (`CollapseStagesToGLSL`), `_n`/`_nh`/`_s` pictures, vertex attributes, fog pass, `r_vertexLight`, `r_mergeLightmaps`, `r_sunlightMode` | COMPARED, but **not in the product**: the Rust material compiler is not linked, the game uses C | `material-catalog`: pack scripts across 4 configurations + torture suites (13 sessions, 102,520 lines, 31 faults) | The product's own path, until the cutover; drawing |
| Materials for pictures without a definition, fonts, `R_RemapShader`, sorting all materials, `shaderlist` | COMPARED, but **not in the product**: the Rust material catalog is not linked, the game uses C | `material-catalog`: implicit lighting modes, `RE_RegisterShader*`, `RE_RegisterShaderFromImage`, internal/external built-ins, `R_RemapShader`, draw sorting, `MAX_SHADERS`, `shaderlist` | The product's own path, until the cutover; `FixRenderCommandList` wiring in draw command list |
| `tcMod` with a mistake, when an earlier material used the same slot | UNKNOWN in C: it shows what the earlier one had there | | Rust does nothing in that slot, on purpose (`material-parse/README.md`) |
| Gloss from exponent or roughness, direction of the sun: the formulas | PARTIAL | `material-parse` and `material-catalog` evaluate them in the checks | No renderer code does yet |
| Stages: `tcMod`, `tcGen`, `rgbGen`, `alphaGen`, `alphaFunc`, blending, animation, culling | PARTIAL | `renderer-scenes`: 24 materials at two times | Other combinations; `lightingSpecular`, `detail`, `polygonOffset`, `videoMap` |
| Fog | COMPARED | `renderer-scenes`: from above and from inside, with a model and blended surfaces, in a generated map | Overlapping volumes, a camera that crosses the surface, marks and lights in fog |
| Mirrors, portals | COMPARED | `renderer-scenes`: mirror; portal still, turned, spinning, out of range | Two in one view, portals on moving models, the bobbing camera |
| `deformVertexes` | COMPARED | `renderer-scenes`: wave, bulge, move, normal, autosprite, autosprite2, text | `projectionShadow`; deforms on models |
| Terrain (layers blended by vertex alpha) | COMPARED | `renderer-scenes`, a generated height field | Real terrain maps |
| Flares | COMPARED: there are none | `renderer-scenes`: WebGL cannot read depth, so the C build turns `r_flares` off again | Flares that are drawn; only a build with another way to read depth would have them |
| Effects: rail, lightning, 15 sprite materials, polygons, marks, dynamic lights, powerup shells | COMPARED | `renderer-scenes`, one time each, mostly with computed pictures because the pack lacks the real ones; `bot-match` counts and hashes what is submitted | The whole course of an effect, the real pictures, explosion models (not in the pack) |
| `RT_BEAM` | PARTIAL | `renderer-scenes`: the C build shows nothing, and that is compared | Why, and whether it ever shows |
| IQM and MDR models, skeletal animation | UNKNOWN | | |
| IQM and MDR models: view culling (`R_MDRCullModel`, `R_CullIQM`) | COMPARED | `skeletal-culling`: 200,000 random views each, answers and r_speeds counters, stub and 11 faults | Real models; frames out of range |
| HDR, shadows, normal and specular maps, SSAO, cube maps | UNKNOWN | | Turned off in all checks |
| 2D drawing | PARTIAL | Demo (HUD), smoke (menu) | Stretched and raw pictures, fonts |
| Resize, `vid_restart`, lost context | UNKNOWN | | |

`renderer-scenes` compares pictures reduced to 64x48 with a recording of the C
renderer, so faults of a few pixels pass. At the cutover run it with
`--baseline-dist`, which compares in full size. Another machine or graphics
driver has not been tried.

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
| Packets | Count, bytes and hash per tick, both directions; with `harness_net` (`sv_net_harness.c`), per-packet fate (`pkt`) and per-tick `net` state/sequence/reliable/queue totals under a seeded loopback schedule | Corpus scheduling is loopback only; fragments during impairment, reliable overflow, timeouts, and rate limits are exercised crates-native by `remote-clients` (M5.3), not in the corpus |
| Client prediction | The view the cgame renders each frame; with `cg_showmiss 1` and `harness_net`, prediction-miss count and worst magnitude from `CG_PRINT` | The predicted player state itself is inside the cgame at no known address |
| Sounds and scenes | Sound starts by name; number and hash of submitted models; view | Pixels are the demo's job |

## Next corpus slices, in order

1. ~~**Network schedule.**~~ Done for loopback loss, delay, reorder, duplicate,
   and prediction misses (`harness/checks/network-schedule/`, using
   `sv_net_harness.c`). Fragments during impairment, reliable command overflow,
   timeouts, and rate limits are exercised crates-native by
   `remote-clients` (M5.3); corpus coverage of them remains open.
2. **More matches.** ~~`oa_shouse`, another seed, skills 1 and 5~~ done
   (`harness/checks/bot-match-maps/`); ~~CTF on `ps37ctf2` in the default
   harness pack~~ done (`harness/checks/ctf-match/`). Open: other team modes
   (TDM, tournament, OpenArena modes), Red-team capture / `capturelimit`, and
   bots on platforms or in lava. Before 7.1.
3. **Server lifecycle.** ~~Map change, mid-match restart, kick, vote,
   intermission, spectator follow, `sv_fps 30` multi-tick frames~~ done
   (`harness/checks/server-lifecycle/`). Open: real-client `reconnect`
   against a separate server process, multi-human/failed votes, time wrap,
   dedicated executable. Several remote clients, dedicated-mode host
   behavior, and scripted reconnect are exercised crates-native by
   `remote-clients` (M5.3). Before 7.1.
4. **Weapons, items, movement.** Scripted: each weapon, powerup and holdable
   with cheats on, and maps with pads, water, ladders and doors.
5. **Menus and settings.** All menus with keyboard and mouse, and a
   configuration written, read and compared. Before 8.1.
6. **Cinematics**, from a generated `.roq`. Before 8.1.
7. **Bot statistics.** Many seeds, so that a redesigned botlib can be judged by
   how well it plays. Needed for 8.2, where no single match can be the same.

An attempt that adds a check updates this file in the same commit.
