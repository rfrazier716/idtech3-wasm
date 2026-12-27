/*
 * stress_game.c -- qagame scaffold for the stress-rail example.
 *
 * Written against the generated header package (shared types + trap
 * prototypes in harness/checks/qvm-traps/generated/) and the spec
 * constants (../../generated/spec_constants.h), following the
 * examples/c-guest recipe: alias the qvm_ types, stub the opaque
 * ones, include the prototypes, write vmMain. No engine headers, no
 * bg_lib/q_shared link: this file plus the generated
 * game_syscalls.asm is the whole module, so the C guest measures
 * the same contract the Rust guest does.
 *
 * S1a scope: full vmMain dispatch, cvar registration, entity
 * allocation in spec order, initial pool state from the spec spawn
 * equations, the rail rider, zone gating (link/unlink), xorshift32
 * RNG with spec consumption order at init, and checkpoint checksum
 * emission. Movers (zone 0) think per spec since S1b, grenades
 * and rockets (zones 1-2) since S2, turrets and the stress
 * room (zones 3-4) since S3: every zone thinks per spec.
 * Allocation counts, order, initial state, and checksum
 * format are real now because S1b parity depends on them.
 *
 * The contract is ../../spec.md. If this file and the Rust guest
 * disagree, the spec is fixed first.
 */

#include "../../../../harness/checks/qvm-traps/generated/shared_types.h"

typedef qvm_vec3_t vec3_t;
typedef qvm_entityState_t entityState_t;
typedef qvm_entityShared_t entityShared_t;
typedef qvm_playerState_t playerState_t;
typedef qvm_usercmd_t usercmd_t;
typedef qvm_trace_t trace_t;
typedef qvm_vmCvar_t vmCvar_t;

typedef int qboolean;
typedef int fileHandle_t;
typedef int fsMode_t;
typedef int clipHandle_t;
typedef struct pc_token_s pc_token_t;
typedef struct qtime_s qtime_t;

/* gentity_t: published prefix (s, r) the engine walks by stride,
 * then module-private state. r is the generated entityShared_t,
 * whose first field is the unused entityState copy the real
 * g_public.h layout carries. */
typedef struct gentity_s {
	entityState_t s;
	entityShared_t r;
	/* ---- private ---- */
	int inuse;
	int classTag;		/* STRESS_CLASS_*; 0 player, -1 temp */
	int zone;		/* 0..4, -1 player/temp */
	int poolIndex;
	vec3_t origin;		/* authoritative origin */
	vec3_t velocity;	/* maintained velocity (spec checksum) */
	float phase;		/* movers */
	int life;		/* grenades/rockets; 0 = dead, awaiting respawn */
	int respawnTick;	/* tick expiry marked respawn; -1 = none */
	int traceQ;		/* movers/turrets: trace fraction * 256 */
	unsigned int thinkerState;
	float accumulator;	/* thinkers */
	int linked;		/* our view of link state */
} gentity_t;

typedef struct {
	playerState_t ps;	/* MUST be first */
	int connected;
	int spawned;
} gclient_t;

#include "../../../../harness/checks/qvm-traps/generated/game_trap_prototypes.h"
#include "../../generated/spec_constants.h"

/* gameExport_t (g_public.h) */
#define GAME_INIT 0
#define GAME_SHUTDOWN 1
#define GAME_CLIENT_CONNECT 2
#define GAME_CLIENT_BEGIN 3
#define GAME_CLIENT_USERINFO_CHANGED 4
#define GAME_CLIENT_DISCONNECT 5
#define GAME_CLIENT_COMMAND 6
#define GAME_CLIENT_THINK 7
#define GAME_RUN_FRAME 8
#define GAME_CONSOLE_COMMAND 9
#define BOTAI_START_FRAME 10

/* bg_public.h / g_public.h / surfaceflags.h constants */
#define ET_GENERAL 0
#define ET_PLAYER 1
#define ET_EVENTS 13
#define TR_STATIONARY 0
#define TR_INTERPOLATE 1
#define CS_GAME_VERSION 20
#define CS_LEVEL_START_TIME 21
#define CS_MODELS 32
#define SVF_NOCLIENT 0x00000001
#define CONTENTS_SOLID 1
#define MASK_SOLID CONTENTS_SOLID
#define MAX_GENTITIES 1024
#define ENTITYNUM_NONE (MAX_GENTITIES - 1)
#define ENTITYNUM_MAX_NORMAL (MAX_GENTITIES - 2)
#define PM_NORMAL 0
#define DEFAULT_VIEWHEIGHT 26
#define STAT_HEALTH 0
#define STAT_MAX_HEALTH 7
#define STAT_TICK 8 /* spec S1a pin: ps.stats[8] = game tick */
#define STAT_ZONE 9 /* spec S5 pin: ps.stats[9] = active zone */

static void GameInit(int levelTime, int randomSeed, int restart);
static void RunFrame(int levelTime);
static void ClientBegin(int clientNum);
static void ClientDisconnect(int clientNum);

int vmMain(int command, int arg0, int arg1, int arg2, int arg3,
		   int arg4, int arg5, int arg6, int arg7, int arg8,
		   int arg9, int arg10, int arg11) {
	(void)arg3; (void)arg4; (void)arg5; (void)arg6; (void)arg7;
	(void)arg8; (void)arg9; (void)arg10; (void)arg11;
	switch (command) {
	case GAME_INIT:
		GameInit(arg0, arg1, arg2);
		return 0;
	case GAME_SHUTDOWN:
		trap_Print("stressrail: shutdown\n");
		return 0;
	case GAME_CLIENT_CONNECT:
		/* Single-client rail; entity 1 is the first pool entity,
		 * so a second client would collide with the pools. */
		if (arg0 != 0) {
			return (int)"stressrail is single-client (sv_maxclients 1)";
		}
		return 0;
	case GAME_CLIENT_BEGIN:
		ClientBegin(arg0);
		return 0;
	case GAME_CLIENT_DISCONNECT:
		ClientDisconnect(arg0);
		return 0;
	case GAME_RUN_FRAME:
		RunFrame(arg0);
		return 0;
	case GAME_CLIENT_USERINFO_CHANGED:
	case GAME_CLIENT_COMMAND:
	case GAME_CLIENT_THINK:	/* usercmds are idle and ignored */
	case BOTAI_START_FRAME:
		return 0;
	case GAME_CONSOLE_COMMAND:
		return 0;
	default:
		trap_Print("stressrail: unknown vmMain command\n");
		return -1;
	}
}

/* ------------------------------------------------------------------ */
/* Globals                                                             */
/* ------------------------------------------------------------------ */

static gentity_t g_entities[MAX_GENTITIES];
static gclient_t g_client;
static int numEntities;
static int levelTime;
static int initLevelTime;
static int tick;
static int activeZone;
static unsigned int rngState;
static int droppedEvents;
static int tempCursor;
static int tempLive[STRESS_TEMP_POOL];
static int tempLiveCount;

/* cvars, read once at GAME_INIT (spec tick model) */
static vmCvar_t cv_seed, cv_rail_speed, cv_movers, cv_grenades,
	cv_rockets, cv_turrets, cv_visible, cv_thinkers, cv_particles,
	cv_all_zones;
static float railSpeed;
static int counts[6];	/* movers grenades rockets turrets visible thinkers */
static int poolStart[6];
static int tempStart;
static int allZonesThink;

static float zoneCenterX[STRESS_ZONE_COUNT];
static float zoneCenterY[STRESS_ZONE_COUNT];

/* S5 local frame: zone directions E/N/E/N/E; u along the rail,
 * v left of the rail (CCW). Local spawn equations from spec.md
 * map to world through here; even zones are identity-plus-center,
 * odd zones rotate 90 degrees: world = (cx - v, cy + u). */
static void LocalToWorld(int zone, float u, float v, float z,
			 vec3_t out) {
	if (zone % 2 == 0) {
		out[0] = zoneCenterX[zone] + u;
		out[1] = zoneCenterY[zone] + v;
	} else {
		out[0] = zoneCenterX[zone] - v;
		out[1] = zoneCenterY[zone] + u;
	}
	out[2] = z;
}
static void LocalVelToWorld(int zone, float vu, float vv, float vz,
			    vec3_t out) {
	if (zone % 2 == 0) {
		out[0] = vu;
		out[1] = vv;
	} else {
		out[0] = -vv;
		out[1] = vu;
	}
	out[2] = vz;
}
static int zonesSeen;

/* ------------------------------------------------------------------ */
/* Small helpers (no libc beyond what we define)                       */
/* ------------------------------------------------------------------ */

/* memset/memcpy are trap symbols (-101/-102 in the generated
 * syscall table), not local code. */
void *memset(void *dest, int c, int count);
void *memcpy(void *dest, const void *src, int count);

static int StrEq(const char *a, const char *b) {
	int i = 0;
	while (a[i] && b[i]) {
		if (a[i] != b[i]) return 0;
		i++;
	}
	return a[i] == b[i];
}

static int StrLen(const char *s) {
	int n = 0;
	while (s[n]) n++;
	return n;
}

/* Append text to buf at *pos, always NUL-terminated. */
static void BufCat(char *buf, int size, int *pos, const char *text) {
	int i = 0;
	while (text[i] && *pos < size - 1) {
		buf[(*pos)++] = text[i++];
	}
	buf[*pos] = 0;
}

static void BufInt(char *buf, int size, int *pos, int value) {
	char tmp[16];
	int n = 0;
	unsigned int u;
	if (value < 0) {
		BufCat(buf, size, pos, "-");
		u = (unsigned int)(-(value + 1)) + 1u;
	} else {
		u = (unsigned int)value;
	}
	do {
		tmp[n++] = (char)('0' + (u % 10u));
		u /= 10u;
	} while (u);
	while (n > 0) {
		char one[2];
		one[0] = tmp[--n];
		one[1] = 0;
		BufCat(buf, size, pos, one);
	}
}

static void BufHex8(char *buf, int size, int *pos, unsigned int value) {
	static const char digits[] = "0123456789abcdef";
	char tmp[9];
	int i;
	for (i = 7; i >= 0; i--) {
		tmp[i] = digits[value & 15u];
		value >>= 4;
	}
	tmp[8] = 0;
	BufCat(buf, size, pos, tmp);
}

static float ClampF(float v, float lo, float hi) {
	if (v < lo) return lo;
	if (v > hi) return hi;
	return v;
}

static int ClampI(int v, int lo, int hi) {
	if (v < lo) return lo;
	if (v > hi) return hi;
	return v;
}

/* Spec triangle wave, exact operation order. */
static float Tri(float p) {
	return p < 0.5f ? (4.0f * p - 1.0f) : (3.0f - 4.0f * p);
}

/* ------------------------------------------------------------------ */
/* RNG: xorshift32, spec algorithm and consumption order               */
/* ------------------------------------------------------------------ */

static unsigned int RngNext(void) {
	unsigned int x = rngState;
	x ^= x << 13;
	x ^= x >> 17;
	x ^= x << 5;
	rngState = x;
	return x;
}

static float RngF32(void) {
	return (float)(RngNext() >> 8) * (1.0f / 16777216.0f);
}

/* ------------------------------------------------------------------ */
/* Entity plumbing                                                     */
/* ------------------------------------------------------------------ */

static void LocateGameData(void) {
	trap_LocateGameData(g_entities, numEntities, (int)sizeof(gentity_t),
						&g_client.ps, (int)sizeof(gclient_t));
}

static void SyncEntityState(gentity_t *ent) {
	int i;
	for (i = 0; i < 3; i++) {
		ent->s.origin[i] = ent->origin[i];
		ent->s.pos.trBase[i] = ent->origin[i];
		ent->r.currentOrigin[i] = ent->origin[i];
		ent->s.pos.trDelta[i] = ent->velocity[i];
	}
	ent->s.pos.trType = TR_INTERPOLATE;
	ent->s.pos.trTime = levelTime;
	ent->s.pos.trDuration = 0;
	ent->s.apos.trType = TR_STATIONARY;
	for (i = 0; i < 3; i++) {
		ent->s.apos.trBase[i] = ent->s.angles[i];
		ent->r.currentAngles[i] = ent->s.angles[i];
	}
}

static void LinkEnt(gentity_t *ent) {
	SyncEntityState(ent);
	trap_LinkEntity(ent);
	ent->linked = 1;
}

static void UnlinkEnt(gentity_t *ent) {
	trap_UnlinkEntity(ent);
	ent->linked = 0;
}

static gentity_t *AllocEntity(int classTag, int zone, int poolIndex) {
	gentity_t *ent;
	if (numEntities >= ENTITYNUM_MAX_NORMAL) {
		trap_Error("stressrail: out of entities\n");
	}
	ent = &g_entities[numEntities];
	memset(ent, 0, sizeof(*ent));
	ent->inuse = 1;
	ent->classTag = classTag;
	ent->zone = zone;
	ent->poolIndex = poolIndex;
	ent->s.number = numEntities;
	ent->s.eType = ET_GENERAL;
	ent->s.generic1 = classTag;
	ent->s.groundEntityNum = ENTITYNUM_NONE;
	ent->r.ownerNum = ENTITYNUM_NONE;
	ent->respawnTick = -1;
	numEntities++;
	LocateGameData();
	return ent;
}

static void SetMinsMaxs(gentity_t *ent, float x, float y, float z0, float z1) {
	ent->r.mins[0] = -x; ent->r.mins[1] = -y; ent->r.mins[2] = z0;
	ent->r.maxs[0] = x; ent->r.maxs[1] = y; ent->r.maxs[2] = z1;
	ent->s.solid = 0;
	ent->r.contents = 0;
}

/* ------------------------------------------------------------------ */
/* Map entity string: zone markers and spawn only. All zone entities   */
/* are spawned programmatically relative to the markers (spec).        */
/* ------------------------------------------------------------------ */

static int ParseInt(const char *s) {
	int sign = 1, value = 0, i = 0;
	if (s[i] == '-') { sign = -1; i++; }
	while (s[i] >= '0' && s[i] <= '9') {
		value = value * 10 + (s[i] - '0');
		i++;
	}
	return sign * value;
}

static float ParseFloat(const char *s) {
	float sign = 1.0f, value = 0.0f, frac = 0.1f;
	int i = 0;
	if (s[i] == '-') { sign = -1.0f; i++; }
	while (s[i] >= '0' && s[i] <= '9') {
		value = value * 10.0f + (float)(s[i] - '0');
		i++;
	}
	if (s[i] == '.') {
		i++;
		while (s[i] >= '0' && s[i] <= '9') {
			value += (float)(s[i] - '0') * frac;
			frac *= 0.1f;
			i++;
		}
	}
	return sign * value;
}

/* Parse "x y z" into origin. */
static void ParseVec3(const char *s, vec3_t origin) {
	int axis = 0, i = 0;
	origin[0] = origin[1] = origin[2] = 0.0f;
	while (s[i] && axis < 3) {
		while (s[i] == ' ') i++;
		if (!s[i]) break;
		origin[axis++] = ParseFloat(s + i);
		while (s[i] && s[i] != ' ') i++;
	}
}

static int ParseEntity(void) {
	char token[1024];
	char classname[64];
	char zoneKey[16];
	vec3_t origin;
	int i;

	classname[0] = 0;
	zoneKey[0] = 0;
	origin[0] = origin[1] = origin[2] = 0.0f;
	if (!trap_GetEntityToken(token, sizeof(token))) {
		return 0;
	}
	if (!StrEq(token, "{")) {
		trap_Error("stressrail: entity string does not start with {\n");
	}
	for (;;) {
		char key[1024];
		char value[1024];
		if (!trap_GetEntityToken(key, sizeof(key))) {
			trap_Error("stressrail: unterminated entity\n");
		}
		if (StrEq(key, "}")) break;
		if (!trap_GetEntityToken(value, sizeof(value))) {
			trap_Error("stressrail: entity key without value\n");
		}
		if (StrEq(key, "classname")) {
			for (i = 0; value[i] && i < 63; i++) classname[i] = value[i];
			classname[i] = 0;
		} else if (StrEq(key, "origin")) {
			ParseVec3(value, origin);
		} else if (StrEq(key, "zone")) {
			for (i = 0; value[i] && i < 15; i++) zoneKey[i] = value[i];
			zoneKey[i] = 0;
		}
	}
	if (StrEq(classname, "info_stress_zone")) {
		int zone = ParseInt(zoneKey);
		if (zone >= 0 && zone < STRESS_ZONE_COUNT) {
			zoneCenterX[zone] = origin[0];
			zoneCenterY[zone] = origin[1];
			zonesSeen |= 1 << zone;
		}
	}
	/* worldspawn, lights, spawn: noted by omission. The rail start
	 * is a spec constant, not the spawn origin. */
	return 1;
}

/* ------------------------------------------------------------------ */
/* Pool initial state: spec spawn equations. RNG consumption order:    */
/* movers phase, grenades spawn, rockets spawn, thinkers state.        */
/* ------------------------------------------------------------------ */

/* Projectile spawn equations (spec zones 1-2). Shared by init
 * (staggered life, no launch event), zone-entry respawn
 * (staggered life; rockets emit launch), and expiry respawn
 * (full life; rockets emit launch). RNG draws in
 * spec order: grenades x,y,z; rockets y,z. */
static void SpawnTempEventFwd(int event, const vec3_t origin, int parm);
static void SpawnGrenade(gentity_t *ent, int i, int life) {
	float rx, ry, rz;
	LocalToWorld(1, -384.0f + (float)(i % 8) * 96.0f,
		     -256.0f + (float)((i / 8) % 4) * 128.0f, 320.0f,
		     ent->origin);
	rx = RngF32(); ry = RngF32(); rz = RngF32();
	LocalVelToWorld(1, (rx - 0.5f) * 240.0f, (ry - 0.5f) * 240.0f,
			100.0f + rz * 200.0f, ent->velocity);
	ent->life = life;
	ent->respawnTick = -1;
	SyncEntityState(ent);
}

static void SpawnRocket(gentity_t *ent, int i, int life, int launch) {
	/* S5 pin: rocket lanes in two banks, |v| in [96, 320], so
	 * no lane sits on the rail (v = 0) and the camera does not
	 * clip through rocket models/trails; nearest lane 96 units
	 * lateral from the rail. */
	LocalToWorld(2, -448.0f,
		     (i % 16) < 8 ? -320.0f + (float)(i % 16) * 32.0f
				  : 96.0f + (float)((i % 16) - 8) * 32.0f,
		     64.0f + (float)(i / 16) * 96.0f, ent->origin);
	ent->velocity[0] = STRESS_ROCKET_SPEED;
	ent->velocity[1] = (RngF32() - 0.5f) * 60.0f;
	ent->velocity[2] = (RngF32() - 0.5f) * 60.0f;
	ent->life = life;
	ent->respawnTick = -1;
	SyncEntityState(ent);
	if (launch) {
		SpawnTempEventFwd(STRESS_EV_LAUNCH, ent->origin, 0);
	}
}

static void InitPools(void) {
	int i;

	/* Zone 0: movers */
	poolStart[0] = numEntities;
	for (i = 0; i < counts[0]; i++) {
		gentity_t *ent = AllocEntity(STRESS_CLASS_MOVER, 0, i);
		ent->s.modelindex = 1;
		SetMinsMaxs(ent, 16.0f, 16.0f, -16.0f, 16.0f);
		ent->phase = RngF32();
		LocalToWorld(0, -448.0f + (float)(i % 16) * 64.0f,
			     320.0f * Tri(ent->phase),
			     64.0f + (float)(i / 16) * 64.0f, ent->origin);
		ent->s.angles[1] = ent->phase < 0.5f ? 90.0f : 270.0f;
		SyncEntityState(ent);
	}

	/* Zone 1: grenades */
	poolStart[1] = numEntities;
	for (i = 0; i < counts[1]; i++) {
		gentity_t *ent = AllocEntity(STRESS_CLASS_GRENADE, 1, i);
		ent->s.modelindex = 2;
		SetMinsMaxs(ent, 8.0f, 8.0f, -8.0f, 8.0f);
		SpawnGrenade(ent, i,
			STRESS_GRENADE_LIFE_TICKS - (i % STRESS_GRENADE_LIFE_TICKS));
	}

	/* Zone 2: rockets */
	poolStart[2] = numEntities;
	for (i = 0; i < counts[2]; i++) {
		gentity_t *ent = AllocEntity(STRESS_CLASS_ROCKET, 2, i);
		ent->s.modelindex = 3;
		SetMinsMaxs(ent, 8.0f, 8.0f, -8.0f, 8.0f);
		SpawnRocket(ent, i,
			STRESS_ROCKET_LIFE_TICKS - (i % STRESS_ROCKET_LIFE_TICKS), 0);
	}

	/* Zone 3: turrets (no RNG draws) */
	poolStart[3] = numEntities;
	for (i = 0; i < counts[3]; i++) {
		gentity_t *ent = AllocEntity(STRESS_CLASS_TURRET, 3, i);
		ent->s.modelindex = 3;
		SetMinsMaxs(ent, 16.0f, 16.0f, 0.0f, 32.0f);
		LocalToWorld(3, -448.0f + (float)(i % 8) * 128.0f,
			     ((i / 8) % 2 == 0) ? -320.0f : 320.0f,
			     32.0f + (float)(i / 16) * 128.0f, ent->origin);
		SyncEntityState(ent);
	}

	/* Zone 4: visible entities (no RNG draws) */
	poolStart[4] = numEntities;
	for (i = 0; i < counts[4]; i++) {
		gentity_t *ent = AllocEntity(STRESS_CLASS_VISIBLE, 4, i);
		int g = i % 240;
		float p;
		ent->s.modelindex = 3;
		SetMinsMaxs(ent, 16.0f, 16.0f, 0.0f, 32.0f);
		p = (float)((i * 7) % 80) / 80.0f;
		LocalToWorld(4, -440.0f + (float)(g % 12) * 80.0f,
			     -330.0f + (float)((g / 12) % 5) * 165.0f
			     + (((g / 12) % 5) == 2 ? 96.0f : 0.0f),
			     48.0f + (float)(g / 60) * 80.0f
			     + 16.0f * (float)(i / 240) + 24.0f * Tri(p),
			     ent->origin);
		ent->s.angles[1] = (float)((i * 15) % 360);
		SyncEntityState(ent);
	}

	/* Zone 4: thinkers, never linked, SVF_NOCLIENT */
	poolStart[5] = numEntities;
	for (i = 0; i < counts[5]; i++) {
		gentity_t *ent = AllocEntity(0, 4, i);
		ent->classTag = 0;
		ent->s.generic1 = 0;
		ent->r.svFlags = SVF_NOCLIENT;
		ent->thinkerState = RngNext();
		ent->accumulator = 0.0f;
		SyncEntityState(ent);
	}

	/* Temp/event pool, round-robin, allocated last */
	tempStart = numEntities;
	for (i = 0; i < STRESS_TEMP_POOL; i++) {
		gentity_t *ent = AllocEntity(-1, -1, i);
		ent->s.eType = ET_EVENTS;
		ent->s.generic1 = 0;
		SyncEntityState(ent);
	}
}

/* ------------------------------------------------------------------ */
/* Init                                                                */
/* ------------------------------------------------------------------ */

static void RegisterCvars(void) {
	trap_Cvar_Register(&cv_seed, "stress_seed", "1337", 0);
	trap_Cvar_Register(&cv_rail_speed, "stress_rail_speed", "256", 0);
	trap_Cvar_Register(&cv_movers, "stress_movers", "64", 0);
	trap_Cvar_Register(&cv_grenades, "stress_grenades", "128", 0);
	trap_Cvar_Register(&cv_rockets, "stress_rockets", "48", 0);
	trap_Cvar_Register(&cv_turrets, "stress_turrets", "32", 0);
	trap_Cvar_Register(&cv_visible, "stress_visible", "240", 0);
	trap_Cvar_Register(&cv_thinkers, "stress_thinkers", "384", 0);
	trap_Cvar_Register(&cv_particles, "stress_particles", "2048", 0);
	trap_Cvar_Register(&cv_all_zones, "stress_all_zones_think", "0", 0);
}

static void GameInit(int initTime, int randomSeed, int restart) {
	int i, total;
	gentity_t *player;
	char buf[128];
	int pos;

	(void)randomSeed;	/* spec RNG seeds from stress_seed only */
	(void)restart;
	levelTime = initTime;
	initLevelTime = initTime;
	tick = 0;
	activeZone = 0;
	droppedEvents = 0;
	tempCursor = 0;
	tempLiveCount = 0;
	zonesSeen = 0;
	memset(g_entities, 0, sizeof(g_entities));
	memset(&g_client, 0, sizeof(g_client));
	for (i = 0; i < STRESS_ZONE_COUNT; i++) {
		zoneCenterX[i] = (float)STRESS_ZONE_CENTERS_X[i];
		zoneCenterY[i] = (float)STRESS_ZONE_CENTERS_Y[i];
	}

	RegisterCvars();
	railSpeed = cv_rail_speed.value;
	counts[0] = ClampI(cv_movers.integer, 0, ENTITYNUM_MAX_NORMAL);
	counts[1] = ClampI(cv_grenades.integer, 0, ENTITYNUM_MAX_NORMAL);
	counts[2] = ClampI(cv_rockets.integer, 0, ENTITYNUM_MAX_NORMAL);
	counts[3] = ClampI(cv_turrets.integer, 0, ENTITYNUM_MAX_NORMAL);
	counts[4] = ClampI(cv_visible.integer, 0, STRESS_VISIBLE_MAX);
	counts[5] = ClampI(cv_thinkers.integer, 0, ENTITYNUM_MAX_NORMAL);
	allZonesThink = cv_all_zones.integer;
	/* Total clamp, spec: at most ENTITYNUM_MAX_NORMAL allocated.
	 * Pools shrink from the last pool backward so allocation order
	 * and earlier pools are preserved. */
	total = 1 + STRESS_TEMP_POOL;
	for (i = 0; i < 6; i++) total += counts[i];
	for (i = 5; i >= 0 && total > ENTITYNUM_MAX_NORMAL; i--) {
		int excess = total - ENTITYNUM_MAX_NORMAL;
		int cut = counts[i] < excess ? counts[i] : excess;
		counts[i] -= cut;
		total -= cut;
	}

	rngState = (unsigned int)cv_seed.integer;
	if (rngState == 0) rngState = STRESS_SEED_DEFAULT;

	/* Player first: entity 0. */
	numEntities = 0;
	player = AllocEntity(0, -1, 0);
	player->s.eType = ET_PLAYER;
	player->s.clientNum = 0;
	player->origin[0] = -384.0f;
	player->origin[1] = 0.0f;
	player->origin[2] = STRESS_RAIL_Z;
	player->velocity[0] = railSpeed;
	SetMinsMaxs(player, 15.0f, 15.0f, -24.0f, 32.0f);
	SyncEntityState(player);

	while (ParseEntity()) {
		/* zone markers */
	}
	if (zonesSeen != 31) {
		trap_Print("stressrail: WARNING missing info_stress_zone "
				   "markers, using spec zone centers\n");
	}

	InitPools();
	LocateGameData();

	/* Model configstrings in pool order (spec): mover, grenade,
	 * rocket. Turrets and visible share the rocket index. */
	trap_SetConfigstring(CS_MODELS + 1, "models/players/sarge/lower.md3");
	trap_SetConfigstring(CS_MODELS + 2, "models/ammo/grenade1.md3");
	trap_SetConfigstring(CS_MODELS + 3, "models/ammo/rocket/rocket.md3");
	trap_SetConfigstring(CS_GAME_VERSION, "stressrail-1");
	pos = 0; buf[0] = 0;
	BufInt(buf, sizeof(buf), &pos, initLevelTime);
	trap_SetConfigstring(CS_LEVEL_START_TIME, buf);

	/* Zone 0 starts linked; other zones link on entry. */
	for (i = 0; i < counts[0]; i++) {
		LinkEnt(&g_entities[poolStart[0] + i]);
	}

	pos = 0; buf[0] = 0;
	BufCat(buf, sizeof(buf), &pos, "stressrail: game initialized entities=");
	BufInt(buf, sizeof(buf), &pos, numEntities);
	BufCat(buf, sizeof(buf), &pos, " zones=");
	BufInt(buf, sizeof(buf), &pos, zonesSeen);
	BufCat(buf, sizeof(buf), &pos, "\n");
	trap_Print(buf);
	(void)StrLen;
	(void)ClampF;
}

/* ------------------------------------------------------------------ */
/* Rail and zone gating                                                */
/* ------------------------------------------------------------------ */

/* S6 rail: arc length s along the E/N/E/N/E staircase with
 * rooms spaced 832 apart and enclosed corridors at the turns
 * (S5 rooms overlapped 384x384 and the open corner let the
 * camera see the next zone's furniture through a full-height
 * 384-wide opening; S6 overlap is a sealed 64x64 corner).
 * Segment lengths 1216, 1664, 1664, 1664, 1216 (total
 * STRESS_RAIL_LENGTH). The rail is tick-parameterized: segment
 * boundaries fall on ticks 70/150/230/310/380 exactly as
 * before, so segment speeds vary (347.4 u/s first/last, 416
 * middle at default railSpeed 256, which is now a scale
 * reference: effective tick te = t * railSpeed / 256). At a
 * boundary the pose belongs to the entered segment. */
static const float railSegStart[5][2] = {
	{ -384.0f, 0.0f }, { 832.0f, 0.0f }, { 832.0f, 1664.0f },
	{ 2496.0f, 1664.0f }, { 2496.0f, 3328.0f }
};
static const float railSegDir[5][2] = {
	{ 1.0f, 0.0f }, { 0.0f, 1.0f }, { 1.0f, 0.0f },
	{ 0.0f, 1.0f }, { 1.0f, 0.0f }
};
static const float railSegBase[5] = {
	0.0f, 1216.0f, 2880.0f, 4544.0f, 6208.0f
};
static const float railSegLen[5] = {
	1216.0f, 1664.0f, 1664.0f, 1664.0f, 1216.0f
};
static const float railSegTickStart[5] = {
	0.0f, 70.0f, 150.0f, 230.0f, 310.0f
};
static const float railSegTickEnd[5] = {
	70.0f, 150.0f, 230.0f, 310.0f, 380.0f
};

static float RailS(int t) {
	float te = (float)t * railSpeed / 256.0f;
	int zone;
	if (te >= 380.0f) return STRESS_RAIL_LENGTH;
	zone = 0;
	while (zone < 4 && te >= railSegTickEnd[zone]) zone++;
	return railSegBase[zone] + railSegLen[zone]
		* (te - railSegTickStart[zone])
		/ (railSegTickEnd[zone] - railSegTickStart[zone]);
}

static int ZoneForS(float s) {
	/* Boundaries at segment bases belong to the entered zone. */
	int zone = 0;
	while (zone < 4 && s >= railSegBase[zone + 1]) zone++;
	return zone;
}

static void RailPose(float s, int zone, vec3_t origin, vec3_t velocity,
		     float *yaw) {
	float d = s - railSegBase[zone];
	origin[0] = railSegStart[zone][0] + railSegDir[zone][0] * d;
	origin[1] = railSegStart[zone][1] + railSegDir[zone][1] * d;
	origin[2] = STRESS_RAIL_Z;
	if (s >= STRESS_RAIL_LENGTH) {
		velocity[0] = 0.0f;
		velocity[1] = 0.0f;
	} else {
		float segSpeed = railSegLen[zone]
			/ (railSegTickEnd[zone] - railSegTickStart[zone])
			* 20.0f * (railSpeed / 256.0f);
		velocity[0] = railSegDir[zone][0] * segSpeed;
		velocity[1] = railSegDir[zone][1] * segSpeed;
	}
	velocity[2] = 0.0f;
	/* S5/S6 pin: view yaw rotates smoothly through each turn,
	 * smoothstep over s in [boundary - 192, boundary + 192]
	 * (384 units, about 1 s at segment speeds, max rate about
	 * 7.3 degrees/tick), centered on the corner; outside the
	 * windows yaw is the segment yaw. Velocity stays the
	 * segment direction; only view/entity yaw smooths. */
	*yaw = (zone % 2 == 0) ? 0.0f : 90.0f;
	{
		int k;
		for (k = 0; k < 4; k++) {
			float b = railSegBase[k + 1];
			if (s >= b - 192.0f && s <= b + 192.0f) {
				float prevYaw = (k % 2 == 0) ? 0.0f : 90.0f;
				float delta = (k % 2 == 0) ? 90.0f : -90.0f;
				float u = (s - (b - 192.0f)) / 384.0f;
				float smooth = u * u * (3.0f - 2.0f * u);
				*yaw = prevYaw + delta * smooth;
			}
		}
	}
}

/* Pool index range for a zone: zone 4 owns visible + thinkers,
 * but thinkers never link. */
static void SetZoneLinked(int zone, int linked) {
	int pool, i;
	if (zone < 4) {
		pool = zone;
		for (i = 0; i < counts[pool]; i++) {
			gentity_t *ent = &g_entities[poolStart[pool] + i];
			if (linked) LinkEnt(ent); else UnlinkEnt(ent);
		}
	} else {
		for (i = 0; i < counts[4]; i++) {
			gentity_t *ent = &g_entities[poolStart[4] + i];
			if (linked) LinkEnt(ent); else UnlinkEnt(ent);
		}
		/* thinkers: never linked, SVF_NOCLIENT (spec) */
	}
}

static void SyncPlayer(float railS, int teleport) {
	gentity_t *player = &g_entities[0];
	playerState_t *ps = &g_client.ps;
	float yaw;
	int i;

	RailPose(railS, activeZone, player->origin, player->velocity,
		 &yaw);
	player->s.angles[0] = 0.0f;
	player->s.angles[1] = yaw;
	player->s.angles[2] = 0.0f;

	for (i = 0; i < 3; i++) {
		ps->origin[i] = player->origin[i];
		ps->velocity[i] = player->velocity[i];
		ps->viewangles[i] = 0.0f;
		ps->delta_angles[i] = 0;
	}
	ps->viewangles[1] = yaw;
	ps->commandTime = levelTime;
	ps->pm_type = PM_NORMAL;
	ps->gravity = 800;
	ps->speed = (int)railSpeed;
	ps->viewheight = DEFAULT_VIEWHEIGHT;
	ps->groundEntityNum = ENTITYNUM_NONE;
	ps->clientNum = 0;
	ps->stats[STAT_HEALTH] = 100;
	ps->stats[STAT_MAX_HEALTH] = 100;
	ps->stats[STAT_TICK] = tick;
	ps->stats[STAT_ZONE] = activeZone;
	if (teleport) {
		ps->eFlags |= 4;	/* EF_TELEPORT_BIT, tick 0 only (spec) */
	} else {
		ps->eFlags &= ~4;
	}
	LinkEnt(player);
}

static void ClientBegin(int clientNum) {
	if (clientNum != 0) return;
	g_client.connected = 1;
	g_client.spawned = 1;
	SyncPlayer(RailS(tick), tick == 0);
	trap_Print("stressrail: client 0 began\n");
}

static void ClientDisconnect(int clientNum) {
	if (clientNum != 0) return;
	UnlinkEnt(&g_entities[0]);
	g_client.connected = 0;
	g_client.spawned = 0;
}

/* ------------------------------------------------------------------ */
/* Temp/event pool: round-robin, one-snapshot life, budget per spec.   */
/* S1a allocates the pool and the spawn path; zone logic that emits    */
/* events lands in S2/S3.                                              */
/* ------------------------------------------------------------------ */

static void FreeTempEntities(void) {
	int i;
	for (i = 0; i < tempLiveCount; i++) {
		UnlinkEnt(&g_entities[tempLive[i]]);
	}
	tempLiveCount = 0;
}

/* Returns 1 if spawned, 0 if dropped by budget/pool (counter is
 * checksum input, so dropping is parity-visible). */
static int SpawnTempEvent(int event, const vec3_t origin, int eventParm) {
	int budget = activeZone == 4 ? 7 : 32;
	gentity_t *ent;
	int i;
	if (tempLiveCount >= budget || tempLiveCount >= STRESS_TEMP_POOL) {
		droppedEvents++;
		return 0;
	}
	ent = &g_entities[tempStart + tempCursor];
	tempCursor = (tempCursor + 1) % STRESS_TEMP_POOL;
	ent->s.eType = ET_EVENTS + event;
	ent->s.eventParm = eventParm;
	for (i = 0; i < 3; i++) ent->origin[i] = origin[i];
	LinkEnt(ent);
	tempLive[tempLiveCount++] = ent->s.number;
	return 1;
}

static void SpawnTempEventFwd(int event, const vec3_t origin, int parm) {
	(void)SpawnTempEvent(event, origin, parm);
}

/* ------------------------------------------------------------------ */
/* Checkpoint checksum: FNV-1a over spec input, in spec order          */
/* ------------------------------------------------------------------ */

static unsigned int HashByte(unsigned int hash, unsigned int byte) {
	hash ^= byte & 255u;
	hash *= 16777619u;
	return hash;
}

static unsigned int HashI32(unsigned int hash, int value) {
	unsigned int u = (unsigned int)value;
	int i;
	for (i = 0; i < 4; i++) {
		hash = HashByte(hash, u & 255u);
		u >>= 8;
	}
	return hash;
}

static unsigned int HashU32(unsigned int hash, unsigned int value) {
	return HashI32(hash, (int)value);
}

/* round(coord * 8), half away from zero, truncating cast. */
static int Quantize(float coord) {
	/* Round half away from zero. The QVM float->int cast rounds to
	 * nearest in this engine, so truncating via cast would double
	 * round; floor/ceil traps give the exact integer first. */
	float v = coord * STRESS_CHECKSUM_QUANTUM;
	return (int)(v >= 0.0f ? floor(v + 0.5f) : ceil(v - 0.5f));
}

static unsigned int HashEntity(unsigned int hash, gentity_t *ent) {
	int i;
	hash = HashI32(hash, ent->classTag);
	for (i = 0; i < 3; i++) hash = HashI32(hash, Quantize(ent->origin[i]));
	for (i = 0; i < 3; i++) hash = HashI32(hash, Quantize(ent->velocity[i]));
	if (ent->zone == 4 && ent->classTag == 0 && ent->s.number >= poolStart[5]
		&& ent->s.number < poolStart[5] + counts[5]) {
		/* thinker: state then accumulator quantized to 1/8 */
		hash = HashU32(hash, ent->thinkerState);
		hash = HashI32(hash, Quantize(ent->accumulator));
	} else if (ent->classTag == STRESS_CLASS_MOVER
		   || ent->classTag == STRESS_CLASS_TURRET) {
		/* S3 pin (reconciled): turrets hash their quantized
		 * trace fraction like movers, else turret trace
		 * state is in no checkpoint hash. */
		hash = HashI32(hash, ent->traceQ);
	} else if (ent->classTag == STRESS_CLASS_GRENADE
			   || ent->classTag == STRESS_CLASS_ROCKET) {
		hash = HashI32(hash, ent->life);
	} else {
		hash = HashI32(hash, 0);
	}
	return hash;
}

static void PrintCheckpoint(void) {
	unsigned int hash = 2166136261u;
	char buf[128];
	int pos = 0, i, pool;

	hash = HashI32(hash, tick);
	hash = HashI32(hash, activeZone);
	hash = HashU32(hash, rngState);
	hash = HashI32(hash, droppedEvents);
	hash = HashEntity(hash, &g_entities[0]);	/* player, number order */
	/* S1b pin: hash every pool in allocation order (pools 0-5;
	 * zone 4 splits into visible pool 4 and thinker pool 5), not
	 * just the active zone. Every checkpoint tick belongs to
	 * zones 1-4, so active-only hashing never covered zone 0
	 * mover state; frozen zones must not drift silently. */
	for (pool = 0; pool < 6; pool++) {
		for (i = 0; i < counts[pool]; i++) {
			hash = HashEntity(hash, &g_entities[poolStart[pool] + i]);
		}
	}

	buf[0] = 0;
	BufCat(buf, sizeof(buf), &pos, "STRESS_CHECKPOINT tick=");
	BufInt(buf, sizeof(buf), &pos, tick);
	BufCat(buf, sizeof(buf), &pos, " zone=");
	BufInt(buf, sizeof(buf), &pos, activeZone);
	BufCat(buf, sizeof(buf), &pos, " hash=");
	BufHex8(buf, sizeof(buf), &pos, hash);
	BufCat(buf, sizeof(buf), &pos, "\n");
	trap_Print(buf);
}

/* ------------------------------------------------------------------ */
/* Zone think: per-zone spec equations (S1b movers, S2 grenades/      */
/* rockets, S3 turrets/stress room).                                   */
/* ------------------------------------------------------------------ */

/* Zone 0 movers (S1b): spec update equations exactly. Phase
 * advances first, the new origin is computed, the trace runs from
 * the previous origin to the new origin before the move commits,
 * and yaw comes from the advanced phase (S1b pins in spec.md).
 * Position comes from the equation regardless of trace result;
 * the trace is load and checksum input. Velocity stays zero (spec
 * initial-state pin: hashed velocity is zero for movers). */
static void ThinkMovers(void) {
	int i;
	for (i = 0; i < counts[0]; i++) {
		gentity_t *ent = &g_entities[poolStart[0] + i];
		float period = 4.0f + (float)(i % 4);
		vec3_t prev, next;
		trace_t trace;
		int axis;

		ent->phase += 0.05f / period;
		if (ent->phase >= 1.0f) ent->phase -= 1.0f;
		for (axis = 0; axis < 3; axis++) {
			prev[axis] = ent->origin[axis];
			next[axis] = ent->origin[axis];
		}
		next[1] = 320.0f * Tri(ent->phase);
		trap_Trace(&trace, prev, ent->r.mins, ent->r.maxs, next,
				   ent->s.number, MASK_SOLID);
		/* Quantized to 1/256, round half up (fraction in [0,1];
		 * S1b pin). floor trap, not a cast: QVM float->int rounds
		 * to nearest in this engine (S1a defect). */
		ent->traceQ = (int)floor(trace.fraction * 256.0f + 0.5f);
		ent->origin[1] = next[1];
		ent->s.angles[1] = ent->phase < 0.5f ? 90.0f : 270.0f;
		if (ent->linked) {
			LinkEnt(ent);
		} else {
			/* stress_all_zones_think: think unlinked, no snapshot */
			SyncEntityState(ent);
		}
	}
}


/* Zone 1 grenades (S2): spec equations exactly. Gravity first,
 * trace origin -> candidate, reflect + tangential friction on
 * impact, bounce event when |d| > 150, then life decrement;
 * expiry emits explosion and marks respawn for step 4 of the
 * following tick (S2 pins in spec.md). Dead grenades (life 0)
 * stay linked/frozen at final origin/velocity until respawn. */
static void ThinkGrenades(void) {
	int i, axis;
	for (i = 0; i < counts[1]; i++) {
		gentity_t *ent = &g_entities[poolStart[1] + i];
		vec3_t candidate;
		trace_t trace;
		if (ent->life <= 0) continue;
		ent->velocity[2] -= STRESS_GRAVITY * 0.05f;
		for (axis = 0; axis < 3; axis++) {
			candidate[axis] = ent->origin[axis]
				+ ent->velocity[axis] * 0.05f;
		}
		trap_Trace(&trace, ent->origin, ent->r.mins, ent->r.maxs,
				   candidate, ent->s.number, MASK_SOLID);
		if (trace.fraction < 1.0f) {
			float nx = trace.plane.normal[0];
			float ny = trace.plane.normal[1];
			float nz = trace.plane.normal[2];
			float d = ent->velocity[0] * nx + ent->velocity[1] * ny
				+ ent->velocity[2] * nz;
			float impact = d < 0.0f ? -d : d;
			float d2;
			for (axis = 0; axis < 3; axis++) {
				ent->origin[axis] = trace.endpos[axis];
			}
			ent->velocity[0] -= (1.0f + STRESS_BOUNCE_RESTITUTION)
				* d * nx;
			ent->velocity[1] -= (1.0f + STRESS_BOUNCE_RESTITUTION)
				* d * ny;
			ent->velocity[2] -= (1.0f + STRESS_BOUNCE_RESTITUTION)
				* d * nz;
			d2 = ent->velocity[0] * nx + ent->velocity[1] * ny
				+ ent->velocity[2] * nz;
			ent->velocity[0] = ent->velocity[0]
				* STRESS_BOUNCE_FRICTION
				+ d2 * (1.0f - STRESS_BOUNCE_FRICTION) * nx;
			ent->velocity[1] = ent->velocity[1]
				* STRESS_BOUNCE_FRICTION
				+ d2 * (1.0f - STRESS_BOUNCE_FRICTION) * ny;
			ent->velocity[2] = ent->velocity[2]
				* STRESS_BOUNCE_FRICTION
				+ d2 * (1.0f - STRESS_BOUNCE_FRICTION) * nz;
			if (impact > 150.0f) {
				SpawnTempEvent(STRESS_EV_BOUNCE, ent->origin, 0);
			}
		} else {
			for (axis = 0; axis < 3; axis++) {
				ent->origin[axis] = candidate[axis];
			}
		}
		ent->life--;
		if (ent->life == 0) {
			SpawnTempEvent(STRESS_EV_EXPLOSION, ent->origin, i);
			ent->respawnTick = tick;
		}
		if (ent->linked) LinkEnt(ent); else SyncEntityState(ent);
	}
}

/* Zone 2 rockets (S2): no gravity. Impact or life expiry emits
 * explosion (eventParm = pool index), life 0, respawn marked for
 * step 4 of the following tick (S2 pins). */
static void ThinkRockets(void) {
	int i, axis;
	for (i = 0; i < counts[2]; i++) {
		gentity_t *ent = &g_entities[poolStart[2] + i];
		vec3_t candidate;
		trace_t trace;
		if (ent->life <= 0) continue;
		for (axis = 0; axis < 3; axis++) {
			candidate[axis] = ent->origin[axis]
				+ ent->velocity[axis] * 0.05f;
		}
		trap_Trace(&trace, ent->origin, ent->r.mins, ent->r.maxs,
				   candidate, ent->s.number, MASK_SOLID);
		if (trace.fraction < 1.0f) {
			for (axis = 0; axis < 3; axis++) {
				ent->origin[axis] = trace.endpos[axis];
			}
			ent->life = 0;
			SpawnTempEvent(STRESS_EV_EXPLOSION, ent->origin, i);
			ent->respawnTick = tick;
		} else {
			for (axis = 0; axis < 3; axis++) {
				ent->origin[axis] = candidate[axis];
			}
			ent->life--;
			if (ent->life == 0) {
				SpawnTempEvent(STRESS_EV_EXPLOSION, ent->origin, i);
				ent->respawnTick = tick;
			}
		}
		if (ent->linked) LinkEnt(ent); else SyncEntityState(ent);
	}
}

/* Zone-entry respawn (S2 pin, reconciled): whole projectile
 * pool respawns fresh in index order at the transition, before
 * that tick's think, staggered life as at init; rockets emit
 * launch per spawn (temp budget applies, drops counted).
 * Clears pending expiry respawns. */
static void RespawnPoolOnEntry(int zone) {
	int i;
	if (zone == 1) {
		for (i = 0; i < counts[1]; i++) {
			gentity_t *ent = &g_entities[poolStart[1] + i];
			SpawnGrenade(ent, i, STRESS_GRENADE_LIFE_TICKS
				- (i % STRESS_GRENADE_LIFE_TICKS));
			LinkEnt(ent);
		}
	} else if (zone == 2) {
		for (i = 0; i < counts[2]; i++) {
			gentity_t *ent = &g_entities[poolStart[2] + i];
			SpawnRocket(ent, i, STRESS_ROCKET_LIFE_TICKS
				- (i % STRESS_ROCKET_LIFE_TICKS), 1);
			LinkEnt(ent);
		}
	}
}

/* Step 4 expiry respawns (S2 pin): only marks from earlier ticks,
 * pool index order, full life; respawned projectiles do not think
 * until the following tick. Rocket launch events emit here. */
static void RespawnExpired(int zone) {
	int i;
	if (zone == 1) {
		for (i = 0; i < counts[1]; i++) {
			gentity_t *ent = &g_entities[poolStart[1] + i];
			if (ent->respawnTick >= 0 && ent->respawnTick < tick) {
				SpawnGrenade(ent, i, STRESS_GRENADE_LIFE_TICKS);
				if (ent->linked) LinkEnt(ent);
				else SyncEntityState(ent);
			}
		}
	} else if (zone == 2) {
		for (i = 0; i < counts[2]; i++) {
			gentity_t *ent = &g_entities[poolStart[2] + i];
			if (ent->respawnTick >= 0 && ent->respawnTick < tick) {
				SpawnRocket(ent, i, STRESS_ROCKET_LIFE_TICKS, 1);
				if (ent->linked) LinkEnt(ent);
				else SyncEntityState(ent);
			}
		}
	}
}

/* Zone 3 turrets (S3, pins reconciled): fixed origin, one trace
 * per tick with the turret's own mins/maxs toward the rail origin
 * plus the spec y/z offset, pass self; trace fraction stored
 * quantized floor(fraction * 256 + 0.5) and hashed like mover
 * trace state. Angles presentation only. Tracer event every 4th
 * tick staggered by index, pool order, budget keyed to active
 * zone. Resume-from-frozen on entry; unlinked think under
 * stress_all_zones_think. */
static void ThinkTurrets(void) {
	int i;
	for (i = 0; i < counts[3]; i++) {
		gentity_t *ent = &g_entities[poolStart[3] + i];
		vec3_t target;
		trace_t trace;
		float dx, dy, dz;
		/* S5: lateral offset along zone 3's v axis (-X). */
		target[0] = g_entities[0].origin[0]
			- (float)((i % 5) - 2) * 32.0f;
		target[1] = g_entities[0].origin[1];
		target[2] = g_entities[0].origin[2]
			+ (float)((i % 3) - 1) * 32.0f;
		trap_Trace(&trace, ent->origin, ent->r.mins, ent->r.maxs,
			   target, ent->s.number, MASK_SOLID);
		ent->traceQ = (int)floor(trace.fraction * 256.0f + 0.5f);
		dx = target[0] - ent->origin[0];
		dy = target[1] - ent->origin[1];
		dz = target[2] - ent->origin[2];
		ent->s.angles[1] = atan2(dy, dx) * 180.0f
			/ 3.14159265358979323846f;
		ent->s.angles[0] = -atan2(dz, sqrt(dx * dx + dy * dy))
			* 180.0f / 3.14159265358979323846f;
		ent->s.angles[2] = 0.0f;
		if (ent->linked) LinkEnt(ent); else SyncEntityState(ent);
		if ((tick + i) % 4 == 0) {
			SpawnTempEvent(STRESS_EV_TRACER, trace.endpos, i);
		}
	}
}

/* Zone 4 visible entities (S3): grid origin recomputed from the
 * spec formula each tick (absolute tick, so zone entry jumps to
 * the current bob/yaw rather than catching up; S3 pin), bob on z,
 * integer yaw, no traces, velocity zero. */
static void ThinkVisible(void) {
	int i;
	for (i = 0; i < counts[4]; i++) {
		gentity_t *ent = &g_entities[poolStart[4] + i];
		int g = i % 240;
		float p = (float)((tick + i * 7) % 80) / 80.0f;
		LocalToWorld(4, -440.0f + (float)(g % 12) * 80.0f,
			     -330.0f + (float)((g / 12) % 5) * 165.0f
			     + (((g / 12) % 5) == 2 ? 96.0f : 0.0f),
			     48.0f + (float)(g / 60) * 80.0f
			     + 16.0f * (float)(i / 240) + 24.0f * Tri(p),
			     ent->origin);
		ent->s.angles[0] = 0.0f;
		ent->s.angles[1] = (float)((tick * 2 + i * 15) % 360);
		ent->s.angles[2] = 0.0f;
		if (ent->linked) LinkEnt(ent); else SyncEntityState(ent);
	}
}

/* Zone 4 thinkers (S3): unlinked, invisible. Per tick the u32
 * state steps xorshift once and the accumulator gains the
 * rng_f32-shaped fraction; every 16th tick staggered by index a
 * point trace adds its fraction (S3 pin: state/accumulator first,
 * then trace; zero mins/maxs; pass ENTITYNUM_NONE). State and
 * accumulator are checksum input. */
static void ThinkThinkers(void) {
	static const vec3_t zeroMins = { 0.0f, 0.0f, 0.0f };
	int i;
	for (i = 0; i < counts[5]; i++) {
		gentity_t *ent = &g_entities[poolStart[5] + i];
		unsigned int x = ent->thinkerState;
		x ^= x << 13;
		x ^= x >> 17;
		x ^= x << 5;
		ent->thinkerState = x;
		ent->accumulator += (float)(x >> 8)
			* (1.0f / 16777216.0f);
		if ((tick + i) % 16 == 0) {
			vec3_t start, end;
			trace_t trace;
			start[0] = zoneCenterX[4];
			start[1] = zoneCenterY[4] - 320.0f
				+ (float)(i % 16) * 40.0f;
			start[2] = 64.0f;
			end[0] = start[0] + 512.0f;
			end[1] = start[1];
			end[2] = start[2];
			trap_Trace(&trace, start, zeroMins, zeroMins, end,
					   ENTITYNUM_NONE, MASK_SOLID);
			ent->accumulator += trace.fraction;
		}
		SyncEntityState(ent);
	}
}

static void ThinkZone(int zone) {
	if (zone == 0) ThinkMovers();
	else if (zone == 1) ThinkGrenades();
	else if (zone == 2) ThinkRockets();
	else if (zone == 3) ThinkTurrets();
	else if (zone == 4) {
		/* S3 pins (reconciled): visible pool, then thinker
		 * pool, then sound starts: 7 launch events per tick
		 * at visible entities (tick * 7 + k) % counts[4],
		 * eventParm 0, subject to the zone-4 temp budget
		 * of 7; none with no visible entities. */
		int k;
		ThinkVisible();
		ThinkThinkers();
		if (counts[4] > 0) {
			for (k = 0; k < 7; k++) {
				int i = (tick * 7 + k) % counts[4];
				SpawnTempEvent(STRESS_EV_LAUNCH,
					g_entities[poolStart[4] + i].origin, 0);
			}
		}
	}
}

static void RunFrame(int newLevelTime) {
	float railS;
	int zone, i;

	levelTime = newLevelTime;

	/* (1) free last tick's temp entities */
	FreeTempEntities();

	/* (2) advance rail, determine active zone, gate on transition */
	railS = RailS(tick);
	zone = ZoneForS(railS);
	if (zone != activeZone) {
		SetZoneLinked(activeZone, 0);
		activeZone = zone;
		SetZoneLinked(activeZone, 1);
		RespawnPoolOnEntry(activeZone);
	}
	SyncPlayer(railS, tick == 0);

	/* (3) zone updates in ascending zone order (S2 pin,
	 * reconciled): only the active zone normally, every zone
	 * (inactive unlinked) under stress_all_zones_think; events
	 * and RNG consumption follow this order. (4) expiry
	 * respawns, pools in zone order. */
	for (i = 0; i < STRESS_ZONE_COUNT; i++) {
		if (i == activeZone || allZonesThink) ThinkZone(i);
	}
	for (i = 1; i <= 2; i++) {
		if (i == activeZone || allZonesThink) RespawnExpired(i);
	}

	/* (5) checkpoint print if due */
	for (i = 0; i < 5; i++) {
		if (tick == STRESS_CHECKPOINT_TICKS[i]) {
			PrintCheckpoint();
		}
	}
	tick++;
}
