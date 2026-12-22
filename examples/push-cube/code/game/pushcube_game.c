/*
===========================================================================
pushcube_game.c -- the game module of the push-cube toy: the guest
program the engine's server side hosts. (Terminology: this file is not
"the server". The engine's server side hosts it, transports usercmds and
snapshots, and maintains collision linking; this module decides the rules.
See docs/tutorials/01-trap-interface.md, "Terminology".)

This is a complete, if deliberately tiny, Quake III "game" module.  It is
compiled to QVM bytecode (qagame.qvm) with q3lcc/q3asm; see
../build-qvms.sh.  The engine loads it when a map starts and then talks to
it through exactly one door: vmMain() below.  Everything the module needs
from the engine (printing, collision traces, linking entities into the
world, ...) goes the other way through "traps": functions like
trap_Trace() whose bodies do not exist in this file at all.  In a QVM
build they are negative-numbered slots in g_syscalls.asm, and the engine
intercepts the call.  That is the whole ABI, and it is why this file can
be read top to bottom as a tour of it.

What the toy does:
  - Parses the map's entity string at GAME_INIT.
  - Spawns each func_pushcube brush entity as a solid, movable cube.
  - Spawns players at info_player_deathmatch.
  - Moves players with simple gravity/acceleration/friction physics,
    traced against the world with trap_Trace().
  - When a player's move trace runs into a cube, tries to shove the cube
    by the same horizontal delta first; the player only advances as far
    as the cube actually moved.  That one idea is the entire game.

Deliberate simplifications (this is a tutorial, not baseq3):
  - No weapons, items, damage, teams, bots, or score.  GAME_CLIENT_COMMAND
    and friends are accepted and ignored.
  - No step-up movement (upstream pmove has PM_StepSlideMove for stairs);
    the toy map is flat, so sliding along planes is enough.
  - Cubes only move horizontally when pushed and fall straight down under
    gravity otherwise.  They do not rotate, and a falling cube does not
    collide with players (its trace mask excludes CONTENTS_BODY).
  - One spawn point is remembered (the first info_player_deathmatch);
    every player spawns there.
===========================================================================
*/

// The engine headers are included by relative path.  q3cpp (the QVM
// preprocessor) resolves quoted includes relative to the including file,
// which is how upstream code includes "../qcommon/q_shared.h"; there is
// no reliable -I flag to lean on.  From examples/push-cube/code/game/
// the repo root is four directories up.
#include "../../../../engine/code/qcommon/q_shared.h"	// vec3_t, playerState_t, entityState_t, usercmd_t, trace_t
#include "../../../../engine/code/game/bg_public.h"	// ET_* entity types, PM_* types, content masks, CS_* configstrings
#include "../../../../engine/code/game/g_public.h"	// gameImport_t/gameExport_t, entityShared_t, SVF_* flags

/*
===========================================================================
Types

The engine's server side does not know this game module's private entity
layout.  It only promises to look at the first two fields of every runtime
entity -- entityState_t (the projection sent to connected clients in
snapshots) followed by entityShared_t (collision/linking state the
engine's server side maintains) -- and at playerState_t as the first field
of every per-connected-client record.  trap_LocateGameData() tells the
engine's server side where our arrays live in guest memory and how big
each element is; it then walks them by that stride, reading and writing
only those published prefix fields, blind to the rest.  Anything after
those fields is this module's alone.
===========================================================================
*/

typedef enum {
	KIND_NONE,
	KIND_PLAYER,
	KIND_CUBE
} entityKind_t;

typedef struct {
	entityState_t	s;		// projection the engine's server side snapshots to connected clients
	entityShared_t	r;		// shared by the engine's server side and this game module
	// ---- everything below is private to this module ----
	qboolean		inuse;
	entityKind_t	kind;
	float			fallVel;	// cubes only: downward speed while falling
	vec3_t			cubeCenter;	// cubes only: brush center rel. to displacement
} gentity_t;

typedef struct {
	playerState_t	ps;		// snapshotted to the owning connected client; MUST be first
	// ---- everything below is private to this module ----
	qboolean		connected;
	qboolean		spawned;
	qboolean		needSpawnAngles;	// apply spawn yaw to the first usercmd
	float			spawnYaw;
} gclient_t;

/*
===========================================================================
Traps we use

Prototypes copied from engine/code/game/g_local.h.  In the QVM build the
definitions come from g_syscalls.asm; in a native DLL build they would
come from g_syscalls.c instead (which refuses to compile under Q3_VM).
===========================================================================
*/
void	trap_Print( const char *text );
void	trap_Error( const char *text ) Q_NO_RETURN;
int		trap_Cvar_VariableIntegerValue( const char *var_name );
void	trap_LocateGameData( gentity_t *gEnts, int numGEntities, int sizeofGEntity_t,
							 playerState_t *gameClients, int sizeofGameClient );
void	trap_SetConfigstring( int num, const char *string );
void	trap_SetBrushModel( gentity_t *ent, const char *name );
void	trap_Trace( trace_t *results, const vec3_t start, const vec3_t mins,
					const vec3_t maxs, const vec3_t end, int passEntityNum,
					int contentmask );
void	trap_LinkEntity( gentity_t *ent );
void	trap_UnlinkEntity( gentity_t *ent );
void	trap_GetUsercmd( int clientNum, usercmd_t *cmd );
qboolean trap_GetEntityToken( char *buffer, int bufferSize );

// va() and friends live in qcommon/q_shared.c, which the build script
// links into both modules (upstream calls these the "shared sources").
char	*QDECL va( char *format, ... );

/*
===========================================================================
Module entry points (defined below vmMain)
===========================================================================
*/
static void		GameInit( int levelTime, int randomSeed, int restart );
static char		*ClientConnect( int clientNum, qboolean firstTime, qboolean isBot );
static void		ClientBegin( int clientNum );
static void		ClientThink( int clientNum );
static void		ClientDisconnect( int clientNum );
static void		RunFrame( int levelTime );

/*
=================
vmMain

This is the only way control passes into the module, and it must be the
very first function compiled into the .qvm file.  The engine calls it
with a gameExport_t command (see g_public.h) and up to twelve integer
arguments; pointers cross the boundary as integers too, which is why
GAME_CLIENT_CONNECT returns its denial string cast to intptr_t (NULL,
i.e. 0, means "let them in").
=================
*/
Q_EXPORT intptr_t vmMain( int command, int arg0, int arg1, int arg2, int arg3,
						  int arg4, int arg5, int arg6, int arg7, int arg8,
						  int arg9, int arg10, int arg11 ) {
	switch ( command ) {
	case GAME_INIT:				// ( levelTime, randomSeed, restart )
		GameInit( arg0, arg1, arg2 );
		return 0;
	case GAME_SHUTDOWN:			// ( restart )
		trap_Print( "pushcube: shutdown\n" );
		return 0;
	case GAME_CLIENT_CONNECT:	// ( clientNum, firstTime, isBot )
		return (intptr_t)ClientConnect( arg0, arg1, arg2 );
	case GAME_CLIENT_BEGIN:		// ( clientNum ) -- fully in the game, spawn them
		ClientBegin( arg0 );
		return 0;
	case GAME_CLIENT_USERINFO_CHANGED:
		return 0;				// we do not track names or models
	case GAME_CLIENT_DISCONNECT:
		ClientDisconnect( arg0 );
		return 0;
	case GAME_CLIENT_COMMAND:	// chat, team changes, votes... not in this toy
		return 0;
	case GAME_CLIENT_THINK:		// ( clientNum ) -- a usercmd just arrived
		ClientThink( arg0 );
		return 0;
	case GAME_RUN_FRAME:		// ( levelTime ) -- once per engine server tick
		RunFrame( arg0 );
		return 0;
	case GAME_CONSOLE_COMMAND:	// return qfalse: not our command
		return qfalse;
	case BOTAI_START_FRAME:		// no bots in the toy
		return 0;
	default:
		trap_Print( va( "pushcube: unknown vmMain command %i\n", command ) );
		return -1;
	}
}

/*
===========================================================================
Globals

QVM modules have no heap worth mentioning; upstream keeps runtime entities
and per-connected-client records in big static arrays and so do we.  MAX_GENTITIES is 1024, and
entity numbers 0..MAX_CLIENTS-1 are reserved for players, so the first
cube is always entity 64 no matter what sv_maxclients is.
===========================================================================
*/

#define PLAYER_MINS_X	-15
#define PLAYER_MAXS_X	15
#define PLAYER_MINS_Z	-24		// MINS_Z in bg_public.h
#define PLAYER_MAXS_Z	32		// DEFAULT_HEIGHT in bg_public.h

#define MOVE_SPEED		320.0f	// Quake III run speed, units/second
#define MOVE_ACCEL		10.0f	// ground acceleration factor
#define MOVE_AIR_ACCEL	1.0f
#define MOVE_FRICTION	6.0f
#define MOVE_GRAVITY	800.0f	// DEFAULT_GRAVITY in bg_public.h
#define JUMP_VELOCITY	270.0f

static gentity_t	g_entities[MAX_GENTITIES];
static gclient_t	g_clients[MAX_CLIENTS];
static int			numEntities;	// high-water mark handed to the engine's server side
static int			maxClients;
static int			levelTime;		// msec, from GAME_INIT/GAME_RUN_FRAME
static int			lastFrameTime;	// for cube gravity in RunFrame

static vec3_t		spawnOrigin;
static float		spawnYaw;
static qboolean		haveSpawn;
static char			worldMessage[MAX_STRING_CHARS];
static char			cubeModelName[16];	// e.g. "*1", for CS_MODELS+1

/*
===========================================================================
Small helpers
===========================================================================
*/

static float ClampFloat( float value, float low, float high ) {
	if ( value < low ) {
		return low;
	}
	if ( value > high ) {
		return high;
	}
	return value;
}

// Tell the engine's server side where our entity and per-connected-client
// arrays live in guest memory (see "Types" above).  This must be repeated
// whenever numEntities grows, or the engine's server side will not know
// the new runtime entity exists (upstream G_Spawn does the same thing).
static void LocateGameData( void ) {
	trap_LocateGameData( g_entities, numEntities, sizeof( gentity_t ),
						 &g_clients[0].ps, sizeof( gclient_t ) );
}

// Allocate a non-player entity.  Player slots are never recycled here.
static gentity_t *AllocEntity( void ) {
	int i;
	gentity_t *ent;

	for ( i = MAX_CLIENTS; i < numEntities; i++ ) {
		if ( !g_entities[i].inuse ) {
			ent = &g_entities[i];
			memset( ent, 0, sizeof( *ent ) );
			ent->inuse = qtrue;
			ent->s.number = i;
			// ownerNum defaults to 0, which would make traces passing
			// entity 0 skip this entity ("don't hit your own missiles").
			// We own nothing, so say so explicitly.
			ent->r.ownerNum = ENTITYNUM_NONE;
			return ent;
		}
	}
	if ( numEntities >= ENTITYNUM_MAX_NORMAL ) {
		trap_Error( "pushcube: out of entities" );
	}
	ent = &g_entities[numEntities];
	memset( ent, 0, sizeof( *ent ) );
	ent->inuse = qtrue;
	ent->s.number = numEntities;
	ent->r.ownerNum = ENTITYNUM_NONE;
	numEntities++;
	LocateGameData();
	return ent;
}

/*
===========================================================================
Spawning

At GAME_INIT the engine holds the map's entity string: a sequence of
{ "key" "value" ... } blocks, exactly as authored in the .map file plus
keys the map compiler added (brush entities gain "model" "*N", where N
is the inline brush model number).  trap_GetEntityToken() walks it one
token at a time; it is only valid during GAME_INIT.
===========================================================================
*/

// Place a cube entity at a displacement from where its brush was
// authored.  Inline brush models keep their map-space coordinates, so
// an entityState origin of (0,0,0) draws and collides exactly where the
// mapper put the brush, and pushing the cube means adding to that
// displacement.  s.origin, s.pos.trBase and r.currentOrigin are kept
// identical: the first is what snapshots carry, the second is the
// trajectory cgame modules interpolate, the third is what the engine's
// server side links and traces against.
static void SetCubeDisplacement( gentity_t *ent, const vec3_t displacement ) {
	VectorCopy( displacement, ent->s.origin );
	VectorCopy( displacement, ent->s.pos.trBase );
	ent->s.pos.trType = TR_INTERPOLATE;	// cgame modules lerp between snapshots
	ent->s.pos.trTime = levelTime;
	ent->s.pos.trDuration = 0;
	VectorClear( ent->s.pos.trDelta );
	VectorCopy( displacement, ent->r.currentOrigin );
	VectorClear( ent->s.angles );
	VectorClear( ent->s.apos.trBase );
	ent->s.apos.trType = TR_STATIONARY;
	VectorClear( ent->r.currentAngles );
	// An entity is invisible to snapshots and traces until it is linked,
	// and must be relinked whenever its position or size changes.
	trap_LinkEntity( ent );
}

static void SpawnCube( const char *model, const vec3_t originKey ) {
	gentity_t *ent;
	vec3_t displacement;
	qboolean originInsideBrush;

	ent = AllocEntity();
	ent->kind = KIND_CUBE;
	ent->s.eType = ET_MOVER;		// cgame draws ET_MOVER as an inline model
	ent->r.svFlags = SVF_USE_CURRENT_ORIGIN;

	// trap_SetBrushModel looks up the inline model ("*1"), copies its
	// bounds into r.mins/r.maxs, sets s.modelindex from the number,
	// marks r.bmodel and r.contents = -1 (solid to everything), and
	// links the entity.  We relink below once the displacement is set.
	trap_SetBrushModel( ent, model );
	ent->s.solid = SOLID_BMODEL;	// linkentity would set this anyway

	// Two authoring conventions exist for brush entities, and the toy
	// supports both:
	//   1. Brush built in place in the room, "origin" at its center
	//      (what our map does: brush x/y in [-32,32], z in [0,64],
	//      origin "0 0 32").  Displacement starts at zero.
	//   2. Brush built around the map origin and placed with "origin".
	//      Displacement starts at the origin key.
	// If the origin key lies inside the brush bounds it is convention 1;
	// a placement origin outside the bounds is convention 2.  (The
	// ambiguous case -- convention 2 with a placement inside its own
	// bounds, near the map origin -- is treated as convention 1.)
	originInsideBrush =
		originKey[0] >= ent->r.mins[0] && originKey[0] <= ent->r.maxs[0] &&
		originKey[1] >= ent->r.mins[1] && originKey[1] <= ent->r.maxs[1] &&
		originKey[2] >= ent->r.mins[2] && originKey[2] <= ent->r.maxs[2];
	if ( originInsideBrush ) {
		VectorClear( displacement );
		VectorCopy( originKey, ent->cubeCenter );
	} else {
		VectorCopy( originKey, displacement );
		VectorClear( ent->cubeCenter );
	}
	SetCubeDisplacement( ent, displacement );

	Q_strncpyz( cubeModelName, model, sizeof( cubeModelName ) );
	trap_Print( va( "pushcube: cube entity %i model %s bounds "
					"(%.0f %.0f %.0f)..(%.0f %.0f %.0f)\n",
					ent->s.number, model,
					ent->r.mins[0], ent->r.mins[1], ent->r.mins[2],
					ent->r.maxs[0], ent->r.maxs[1], ent->r.maxs[2] ) );
}

// Parse one { ... } block's keys and spawn whatever it describes.
// Returns qfalse when the entity string is exhausted.
static qboolean ParseEntity( void ) {
	char token[MAX_TOKEN_CHARS];
	char classname[64];
	char model[64];
	char message[MAX_STRING_CHARS];
	vec3_t origin;
	float angle;

	classname[0] = '\0';
	model[0] = '\0';
	message[0] = '\0';
	VectorClear( origin );
	angle = 0;

	if ( !trap_GetEntityToken( token, sizeof( token ) ) ) {
		return qfalse;
	}
	if ( strcmp( token, "{" ) ) {
		trap_Error( "pushcube: entity string does not start with {" );
	}
	for ( ;; ) {
		char key[MAX_TOKEN_CHARS];
		char value[MAX_TOKEN_CHARS];

		if ( !trap_GetEntityToken( key, sizeof( key ) ) ) {
			trap_Error( "pushcube: unterminated entity in entity string" );
		}
		if ( !strcmp( key, "}" ) ) {
			break;
		}
		if ( !trap_GetEntityToken( value, sizeof( value ) ) ) {
			trap_Error( "pushcube: entity key without a value" );
		}
		if ( !strcmp( key, "classname" ) ) {
			Q_strncpyz( classname, value, sizeof( classname ) );
		} else if ( !strcmp( key, "model" ) ) {
			Q_strncpyz( model, value, sizeof( model ) );
		} else if ( !strcmp( key, "origin" ) ) {
			sscanf( value, "%f %f %f", &origin[0], &origin[1], &origin[2] );
		} else if ( !strcmp( key, "angle" ) ) {
			angle = atof( value );
		} else if ( !strcmp( key, "message" ) ) {
			Q_strncpyz( message, value, sizeof( message ) );
		}
		// Every other key (targetname, light, _color, ...) is ignored.
	}

	if ( !strcmp( classname, "worldspawn" ) ) {
		// Not a real entity; the world brushes are model *0 and the
		// renderer draws them from the BSP without our help.  Only the
		// optional message is worth keeping.
		Q_strncpyz( worldMessage, message, sizeof( worldMessage ) );
	} else if ( !strcmp( classname, "func_pushcube" ) ) {
		// The map compiler writes "model" "*1" for the first brush
		// entity; fall back to that if a hand-written entity string
		// omits it.
		SpawnCube( model[0] ? model : "*1", origin );
	} else if ( !strcmp( classname, "info_player_deathmatch" ) ||
				!strcmp( classname, "info_player_start" ) ) {
		if ( !haveSpawn ) {
			VectorCopy( origin, spawnOrigin );
			spawnYaw = angle;
			haveSpawn = qtrue;
		}
	}
	// light, misc_*, target_* and anything else: silently skipped, so
	// the toy map can carry editor-only entities without breaking.
	return qtrue;
}

static void GameInit( int initLevelTime, int randomSeed, int restart ) {
	int i;

	(void)randomSeed;	// nothing here is random; upstream seeds srand()
	(void)restart;

	levelTime = initLevelTime;
	lastFrameTime = initLevelTime;

	memset( g_entities, 0, sizeof( g_entities ) );
	memset( g_clients, 0, sizeof( g_clients ) );
	haveSpawn = qfalse;
	worldMessage[0] = '\0';
	cubeModelName[0] = '\0';
	VectorSet( spawnOrigin, 0, 0, 64 );	// fallback if the map has no spawn
	spawnYaw = 0;

	maxClients = trap_Cvar_VariableIntegerValue( "sv_maxclients" );
	if ( maxClients < 1 || maxClients > MAX_CLIENTS ) {
		maxClients = MAX_CLIENTS;
	}

	// Reserve the player slots up front, even if nobody connects, so
	// entity numbers below MAX_CLIENTS are always players.
	numEntities = MAX_CLIENTS;
	for ( i = 0; i < MAX_CLIENTS; i++ ) {
		g_entities[i].s.number = i;
		g_entities[i].s.eType = ET_INVISIBLE;
		g_entities[i].r.ownerNum = ENTITYNUM_NONE;
		g_entities[i].kind = KIND_PLAYER;
	}
	LocateGameData();

	while ( ParseEntity() ) {
		// spawn everything in the entity string
	}

	if ( !haveSpawn ) {
		trap_Print( "pushcube: WARNING no info_player_deathmatch, "
					"spawning at 0 0 64\n" );
	}
	if ( !cubeModelName[0] ) {
		trap_Print( "pushcube: WARNING no func_pushcube in this map\n" );
	}

	// Configstrings are the reliable engine-server-side -> connected-client
	// text channel (set by this game module, transported by the engine); they
	// are cleared by the engine at level start and resent on change.
	// Our cgame reads the map name out of CS_SERVERINFO (which the
	// engine maintains) and does not check CS_GAME_VERSION, but setting
	// it keeps a mismatched upstream cgame from silently half-working.
	trap_SetConfigstring( CS_GAME_VERSION, "pushcube-1" );
	trap_SetConfigstring( CS_LEVEL_START_TIME, va( "%i", levelTime ) );
	trap_SetConfigstring( CS_MESSAGE, worldMessage );
	if ( cubeModelName[0] ) {
		// CS_MODELS+1 is where upstream publishes inline model 1.
		trap_SetConfigstring( CS_MODELS + 1, cubeModelName );
	}

	trap_Print( "pushcube: game initialized\n" );
}

/*
===========================================================================
Clients
===========================================================================
*/

// Copy the authoritative playerState into the entityState that snapshots
// carry, and relink so collision/PVS see the new position.
static void SyncPlayerEntity( int clientNum ) {
	gentity_t *ent;
	playerState_t *ps;

	ent = &g_entities[clientNum];
	ps = &g_clients[clientNum].ps;

	ent->s.eType = ET_PLAYER;
	ent->s.clientNum = clientNum;
	VectorCopy( ps->origin, ent->s.origin );
	VectorCopy( ps->origin, ent->s.pos.trBase );
	ent->s.pos.trType = TR_INTERPOLATE;
	ent->s.pos.trTime = levelTime;
	ent->s.pos.trDuration = 0;
	VectorCopy( ps->velocity, ent->s.pos.trDelta );
	VectorSet( ent->s.angles, 0, ps->viewangles[YAW], 0 );
	VectorCopy( ent->s.angles, ent->s.apos.trBase );
	ent->s.apos.trType = TR_INTERPOLATE;
	ent->s.groundEntityNum = ps->groundEntityNum;
	ent->s.weapon = WP_NONE;

	VectorCopy( ps->origin, ent->r.currentOrigin );
	VectorCopy( ent->s.angles, ent->r.currentAngles );
	VectorSet( ent->r.mins, PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z );
	VectorSet( ent->r.maxs, PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z );
	ent->r.contents = CONTENTS_BODY;
	trap_LinkEntity( ent );	// also encodes s.solid from mins/maxs
}

static void SpawnPlayer( int clientNum ) {
	gclient_t *client;
	playerState_t *ps;

	client = &g_clients[clientNum];
	ps = &client->ps;
	memset( ps, 0, sizeof( *ps ) );

	VectorCopy( spawnOrigin, ps->origin );
	// Spawn a little above the authored point and drop in, as upstream
	// does (+9 in g_client.c).  Exactly coplanar with the floor, the
	// first movement trace reports startsolid and the player falls
	// through the world -- found by actually running the example.
	ps->origin[2] += 9;
	VectorClear( ps->velocity );
	VectorSet( ps->viewangles, 0, spawnYaw, 0 );
	ps->pm_type = PM_NORMAL;
	ps->gravity = (int)MOVE_GRAVITY;
	ps->speed = (int)MOVE_SPEED;
	ps->viewheight = DEFAULT_VIEWHEIGHT;
	ps->groundEntityNum = ENTITYNUM_NONE;
	ps->clientNum = clientNum;
	ps->weapon = WP_NONE;
	ps->stats[STAT_HEALTH] = 100;
	ps->stats[STAT_MAX_HEALTH] = 100;

	client->spawned = qtrue;
	client->needSpawnAngles = qtrue;
	client->spawnYaw = spawnYaw;

	g_entities[clientNum].inuse = qtrue;
	SyncPlayerEntity( clientNum );
	trap_Print( va( "pushcube: client %i spawned at %.0f %.0f %.0f\n",
					clientNum, ps->origin[0], ps->origin[1], ps->origin[2] ) );
}

static char *ClientConnect( int clientNum, qboolean firstTime, qboolean isBot ) {
	(void)firstTime;
	(void)isBot;	// a bot would just stand there; let it in anyway
	if ( clientNum < 0 || clientNum >= maxClients ) {
		return "Server is full";
	}
	g_clients[clientNum].connected = qtrue;
	g_clients[clientNum].spawned = qfalse;
	return NULL;	// NULL allows the connection
}

static void ClientBegin( int clientNum ) {
	if ( clientNum < 0 || clientNum >= maxClients ) {
		return;
	}
	g_clients[clientNum].connected = qtrue;
	SpawnPlayer( clientNum );
}

static void ClientDisconnect( int clientNum ) {
	gentity_t *ent;

	if ( clientNum < 0 || clientNum >= MAX_CLIENTS ) {
		return;
	}
	ent = &g_entities[clientNum];
	trap_UnlinkEntity( ent );	// stop sending it and colliding with it
	ent->inuse = qfalse;
	ent->s.eType = ET_INVISIBLE;
	ent->s.solid = 0;
	ent->r.contents = 0;
	g_clients[clientNum].connected = qfalse;
	g_clients[clientNum].spawned = qfalse;
}

/*
===========================================================================
Movement and pushing

ClientThink runs once per usercmd the engine's client side sends
(typically 20-125
times a second).  The usercmd carries view angles and forward/right/up
move axes in [-127,127]; everything else -- where the player ends up --
is decided here, authoritatively.  The cgame predicts the same motion
naively for responsiveness and blends back to what we report.
===========================================================================
*/


// Sweep the cube's AABB by delta.  Two traps for the unwary, both found
// by running the example: the trace must start at the brush *center*
// (displacement + cubeCenter), not at the displacement, or the box is
// offset by the authored origin; and r.mins/r.maxs are expanded by one
// unit for linking, so sweeping them verbatim starts solid in the
// floor the cube rests on.  Inset them back (plus a hair) for traces.
static void CubeTrace( gentity_t *cube, const vec3_t delta, trace_t *trace ) {
	vec3_t start, end, mins, maxs;
	int i;

	VectorAdd( cube->r.currentOrigin, cube->cubeCenter, start );
	VectorAdd( start, delta, end );
	for ( i = 0; i < 3; i++ ) {
		mins[i] = cube->r.mins[i] + 1.5f;
		maxs[i] = cube->r.maxs[i] - 1.5f;
	}
	trap_Trace( trace, start, mins, maxs, end,
				cube->s.number, CONTENTS_SOLID | CONTENTS_PLAYERCLIP );
}

// Try to move a cube by a horizontal delta.  The cube is traced as its
// brush model's axis-aligned bounds (r.mins/r.maxs, filled in by
// trap_SetBrushModel) swept from its current displacement to the target
// displacement, ignoring itself via passEntityNum.  The mask excludes
// CONTENTS_BODY, so the pushing player (and bystanders) never block the
// cube; world brushes, playerclip and other cubes do.  On success the
// cube is moved by whatever fraction of the delta was clear, relinked,
// and that fraction is reported so the player can advance accordingly.
static qboolean TryPushCube( gentity_t *cube, const vec3_t delta,
							 float *movedFraction ) {
	trace_t trace;
	vec3_t start, displacement;

	*movedFraction = 0;
	VectorCopy( cube->r.currentOrigin, start );
	CubeTrace( cube, delta, &trace );
	if ( trace.startsolid || trace.allsolid || trace.fraction <= 0 ) {
		return qfalse;	// wedged against a wall (or inside something)
	}
	*movedFraction = trace.fraction;
	VectorMA( start, trace.fraction, delta, displacement );
	SetCubeDisplacement( cube, displacement );
	return qtrue;
}

// Is there ground within a unit below the player?  Returns the entity
// number stood on (ENTITYNUM_WORLD for world brushes, a cube's number
// if the player is standing on the cube) or ENTITYNUM_NONE.
static int GroundCheck( int clientNum, const vec3_t origin ) {
	trace_t trace;
	vec3_t mins, maxs, end;

	VectorSet( mins, PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z );
	VectorSet( maxs, PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z );
	VectorCopy( origin, end );
	end[2] -= 1.0f;
	trap_Trace( &trace, origin, mins, maxs, end, clientNum, MASK_PLAYERSOLID );
	if ( trace.fraction < 1.0f && trace.plane.normal[2] > 0.7f ) {
		return trace.entityNum;
	}
	return ENTITYNUM_NONE;
}

// Move the player by velocity*dt, sliding along whatever is hit, and
// pushing cubes out of the way when possible.  This is a small
// slide-move loop in the spirit of upstream bg_slidemove.c.
static void SlideMove( int clientNum, playerState_t *ps, float dt ) {
	vec3_t mins, maxs, remaining;
	int iteration;

	VectorSet( mins, PLAYER_MINS_X, PLAYER_MINS_X, PLAYER_MINS_Z );
	VectorSet( maxs, PLAYER_MAXS_X, PLAYER_MAXS_X, PLAYER_MAXS_Z );
	VectorScale( ps->velocity, dt, remaining );

	for ( iteration = 0; iteration < 4; iteration++ ) {
		trace_t trace;
		vec3_t end;
		float dot;

		if ( VectorLength( remaining ) < 0.001f ) {
			break;
		}
		VectorAdd( ps->origin, remaining, end );
		// MASK_PLAYERSOLID = SOLID|PLAYERCLIP|BODY: walls, clip brushes,
		// other players, and cubes (whose contents is -1) all collide.
		trap_Trace( &trace, ps->origin, mins, maxs, end, clientNum,
					MASK_PLAYERSOLID );

		if ( trace.startsolid || trace.allsolid ) {
			// Somehow embedded (a cube was shoved into us, say).  A
			// trace that starts solid reports fraction 0 in every
			// direction, so the only way out is to allow the move
			// and let the next step sort it out.
			VectorCopy( end, ps->origin );
			break;
		}

		VectorCopy( trace.endpos, ps->origin );
		if ( trace.fraction >= 1.0f ) {
			break;	// moved the whole way
		}
		VectorScale( remaining, 1.0f - trace.fraction, remaining );

		// The push: we ran into a cube.  Offer it the horizontal part
		// of the move we still want to make.  If it slides the full
		// amount, retry our move -- the way is now clear.  If it only
		// moved partway (it is near a wall), shrink our remaining move
		// to match and retry; the next trace will stop us at the cube
		// and the push attempt after that will fail and slide instead.
		if ( trace.entityNum >= MAX_CLIENTS &&
			 trace.entityNum < numEntities &&
			 g_entities[trace.entityNum].kind == KIND_CUBE ) {
			vec3_t pushDelta;
			float movedFraction;

			VectorSet( pushDelta, remaining[0], remaining[1], 0 );
			if ( VectorLength( pushDelta ) > 0.001f &&
				 TryPushCube( &g_entities[trace.entityNum], pushDelta,
							  &movedFraction ) ) {
				if ( movedFraction < 1.0f ) {
					VectorScale( remaining, movedFraction, remaining );
				}
				continue;
			}
		}

		// Ordinary wall/floor/ceiling (or an unpushable cube): remove
		// the into-the-plane component from both the remaining move
		// and the velocity, then loop to spend what is left sliding
		// along the surface.
		dot = DotProduct( remaining, trace.plane.normal );
		if ( dot < 0 ) {
			VectorMA( remaining, -dot, trace.plane.normal, remaining );
		}
		dot = DotProduct( ps->velocity, trace.plane.normal );
		if ( dot < 0 ) {
			VectorMA( ps->velocity, -dot, trace.plane.normal, ps->velocity );
		}
		if ( trace.plane.normal[2] > 0.7f ) {
			ps->groundEntityNum = trace.entityNum;
		}
	}
}

// One physics step of at most ~20 msec.  ClientThink splits long usercmd
// gaps into several of these so a lag spike cannot tunnel through the
// cube or a wall in a single trace.
static void MoveStep( int clientNum, playerState_t *ps,
					  const usercmd_t *cmd, float dt ) {
	vec3_t forward, right, wishDir;
	float wishSpeed, accel, currentSpeed, addSpeed;
	qboolean onGround;

	onGround = ( ps->groundEntityNum != ENTITYNUM_NONE );

	// Ground friction: bleed horizontal speed before accelerating, so
	// releasing the keys stops the player instead of ice-skating.
	if ( onGround ) {
		float speed, drop, scale;

		speed = sqrt( ps->velocity[0] * ps->velocity[0] +
					  ps->velocity[1] * ps->velocity[1] );
		if ( speed > 0 ) {
			drop = speed * MOVE_FRICTION * dt;
			scale = ( speed - drop > 0 ) ? ( speed - drop ) / speed : 0;
			ps->velocity[0] *= scale;
			ps->velocity[1] *= scale;
		}
	}

	// Wish direction from the view yaw and the move axes.  Pitch is
	// ignored for movement (looking down should not slow you down),
	// exactly as in upstream ground movement.  AngleVectors is from
	// qcommon/q_math.c; right points to the player's right hand.
	{
		vec3_t yawOnly;

		VectorSet( yawOnly, 0, ps->viewangles[YAW], 0 );
		AngleVectors( yawOnly, forward, right, NULL );
	}
	wishDir[0] = forward[0] * cmd->forwardmove + right[0] * cmd->rightmove;
	wishDir[1] = forward[1] * cmd->forwardmove + right[1] * cmd->rightmove;
	wishDir[2] = 0;
	wishSpeed = VectorNormalize( wishDir ) * ( MOVE_SPEED / 127.0f );
	if ( wishSpeed > MOVE_SPEED ) {
		wishSpeed = MOVE_SPEED;
	}

	// Accelerate toward the wish velocity, but never past wishSpeed
	// along wishDir.  This is the classic Quake accelerate: the cap is
	// on the component along wishDir, which is what makes strafing
	// into a turn gain speed in the real game.
	accel = onGround ? MOVE_ACCEL : MOVE_AIR_ACCEL;
	currentSpeed = DotProduct( ps->velocity, wishDir );
	addSpeed = wishSpeed - currentSpeed;
	if ( addSpeed > 0 ) {
		float accelSpeed = accel * dt * wishSpeed;

		if ( accelSpeed > addSpeed ) {
			accelSpeed = addSpeed;
		}
		VectorMA( ps->velocity, accelSpeed, wishDir, ps->velocity );
	}

	// Jump or gravity.  upmove is the jump key (space by default).
	if ( onGround && cmd->upmove > 10 ) {
		ps->velocity[2] = JUMP_VELOCITY;
		ps->groundEntityNum = ENTITYNUM_NONE;
		onGround = qfalse;
	} else {
		ps->velocity[2] -= MOVE_GRAVITY * dt;
		if ( ps->velocity[2] < -1000.0f ) {
			ps->velocity[2] = -1000.0f;
		}
	}

	SlideMove( clientNum, ps, dt );

	// Refresh ground contact for the next step and for the snapshot.
	if ( ps->velocity[2] <= 0 ) {
		ps->groundEntityNum = GroundCheck( clientNum, ps->origin );
		if ( ps->groundEntityNum != ENTITYNUM_NONE &&
			 ps->velocity[2] < 0 ) {
			ps->velocity[2] = 0;
		}
	} else {
		ps->groundEntityNum = ENTITYNUM_NONE;
	}
}

static void ClientThink( int clientNum ) {
	gclient_t *client;
	playerState_t *ps;
	usercmd_t cmd;
	int msec, steps, i;
	float dt;

	if ( clientNum < 0 || clientNum >= maxClients ) {
		return;
	}
	client = &g_clients[clientNum];
	if ( !client->connected ) {
		return;
	}
	if ( !client->spawned ) {
		SpawnPlayer( clientNum );
	}
	ps = &client->ps;

	// trap_GetUsercmd hands us the newest command the engine's server side
	// has received from this connected client.  Its serverTime is that
	// client's clock
	// for when the command was made; the gap since the last command we
	// executed is how much physics to run.
	trap_GetUsercmd( clientNum, &cmd );

	// View angles arrive as 16-bit fixed point.  delta_angles is the
	// offset the game adds (spawns, teleporters); on the first command
	// after spawning we choose it so the player faces the spawn yaw
	// regardless of where their mouse happened to point.
	if ( client->needSpawnAngles ) {
		ps->delta_angles[PITCH] = -cmd.angles[PITCH];
		ps->delta_angles[YAW] = ANGLE2SHORT( client->spawnYaw ) -
								cmd.angles[YAW];
		ps->delta_angles[ROLL] = -cmd.angles[ROLL];
		client->needSpawnAngles = qfalse;
		ps->commandTime = cmd.serverTime;
	}
	for ( i = 0; i < 3; i++ ) {
		ps->viewangles[i] = SHORT2ANGLE( cmd.angles[i] + ps->delta_angles[i] );
	}

	msec = cmd.serverTime - ps->commandTime;
	if ( msec < 1 ) {
		return;	// duplicate or out-of-order command; angles already set
	}
	if ( msec > 100 ) {
		// A long stall (lag, alt-tab) should not become one huge
		// physics step.  Clamping means the player moves in slow
		// motion relative to their clock until they catch up, which
		// is the standard trade.
		msec = 100;
	}
	ps->commandTime = cmd.serverTime;

	steps = ( msec + 19 ) / 20;
	dt = ( msec / 1000.0f ) / steps;
	for ( i = 0; i < steps; i++ ) {
		MoveStep( clientNum, ps, &cmd, dt );
	}

		 ps->velocity[0], ps->velocity[1], ps->velocity[2], ps->groundEntityNum) ); }
	SyncPlayerEntity( clientNum );
}

/*
===========================================================================
Per-frame work

GAME_RUN_FRAME arrives once per engine server tick (sv_fps, default 20)
with
the new level time, whether or not any usercmds arrived.  Player motion
is driven by usercmds in ClientThink; here we only let unsupported
cubes fall and refresh player entity states for the next snapshot.
===========================================================================
*/

static void CubeGravity( gentity_t *cube, float dt ) {
	trace_t trace;
	vec3_t start, end, displacement;

	VectorCopy( cube->r.currentOrigin, start );

	// Probe a unit down: if the cube is resting on something, the
	// swept bounds hit almost immediately.
	VectorSet( end, 0, 0, -1.0f );
	CubeTrace( cube, end, &trace );
	if ( trace.fraction < 1.0f ) {
		cube->fallVel = 0;
		return;
	}

	cube->fallVel -= MOVE_GRAVITY * dt;
	if ( cube->fallVel < -1000.0f ) {
		cube->fallVel = -1000.0f;
	}
	VectorSet( end, 0, 0, cube->fallVel * dt );
	CubeTrace( cube, end, &trace );
	if ( trace.startsolid || trace.allsolid ) {
		cube->fallVel = 0;
		return;
	}
	{
		vec3_t fallDelta;

		VectorSet( fallDelta, 0, 0, cube->fallVel * dt );
		VectorMA( start, trace.fraction, fallDelta, displacement );
	}
	SetCubeDisplacement( cube, displacement );
	if ( trace.fraction < 1.0f ) {
		cube->fallVel = 0;
	}
}

static void RunFrame( int newLevelTime ) {
	float dt;
	int i;

	dt = ClampFloat( ( newLevelTime - lastFrameTime ) / 1000.0f, 0, 0.1f );
	levelTime = newLevelTime;
	lastFrameTime = newLevelTime;

	for ( i = MAX_CLIENTS; i < numEntities; i++ ) {
		if ( g_entities[i].inuse && g_entities[i].kind == KIND_CUBE &&
			 dt > 0 ) {
			CubeGravity( &g_entities[i], dt );
		}
	}
	for ( i = 0; i < maxClients; i++ ) {
		if ( g_clients[i].connected && g_clients[i].spawned ) {
			SyncPlayerEntity( i );
		}
	}
}

/*
===========================================================================
Com_Printf / Com_Error

qcommon/q_shared.c (linked into this module for va(), Info_ValueForKey()
and friends) expects the module to provide these two.  Upstream
g_main.c does exactly this: format into a buffer, hand it to the trap.
===========================================================================
*/

void QDECL Com_Printf( const char *msg, ... ) {
	va_list argptr;
	char text[1024];

	va_start( argptr, msg );
	Q_vsnprintf( text, sizeof( text ), msg, argptr );
	va_end( argptr );
	trap_Print( text );
}

void QDECL Com_Error( int level, const char *error, ... ) {
	va_list argptr;
	char text[1024];

	(void)level;
	va_start( argptr, error );
	Q_vsnprintf( text, sizeof( text ), error, argptr );
	va_end( argptr );
	trap_Error( text );
}
