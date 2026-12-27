/*
 * stress_cgame.c -- cgame scaffold for the stress-rail example.
 *
 * Same generated-header recipe as stress_game.c: alias the qvm_
 * shared types, stub opaque types, include the generated cgame trap
 * prototypes and the spec constants. No engine headers, no
 * bg_lib/q_shared link.
 *
 * S1a scope: CG_INIT media registration in spec order, snapshot
 * fetch/interpolation, rendering known-class entities with their
 * models, rail-rider camera (snapshot player origin + view height,
 * yaw/pitch 0, no prediction), one-line HUD, event sounds, and the
 * cgame checkpoint checksum + screenshot command. S2 adds rocket
 * trails, dynamic lights, and explosion particles (particle
 * scheme pinned in spec.md). S3 adds tracer beams and the
 * stress-room particle flood.
 *
 * Contract: ../../spec.md.
 */

#include "../../../../harness/checks/qvm-traps/generated/shared_types.h"

typedef qvm_vec3_t vec3_t;
typedef qvm_entityState_t entityState_t;
typedef qvm_playerState_t playerState_t;
typedef qvm_usercmd_t usercmd_t;
typedef qvm_trace_t trace_t;
typedef qvm_vmCvar_t vmCvar_t;
typedef qvm_gameState_t gameState_t;
typedef qvm_glconfig_t glconfig_t;
typedef qvm_snapshot_t snapshot_t;
typedef qvm_refEntity_t refEntity_t;
typedef qvm_refdef_t refdef_t;

typedef int qboolean;
typedef int fileHandle_t;
typedef int fsMode_t;
typedef int qhandle_t;
typedef int sfxHandle_t;
typedef int clipHandle_t;
typedef int e_status;
typedef struct pc_token_s pc_token_t;
typedef struct qtime_s qtime_t;
typedef struct markFragment_s markFragment_t;
/* polyVert_t (renderercommon/tr_types.h): xyz, st, modulate. */
typedef struct polyVert_s {
	vec3_t xyz;
	float st[2];
	unsigned char modulate[4];
} polyVert_t;
typedef struct fontInfo_s fontInfo_t;
typedef struct orientation_s {
	vec3_t origin;
	vec3_t axis[3];
} orientation_t;

#include "../../../../harness/checks/qvm-traps/generated/cgame_trap_prototypes.h"
#include "../../generated/spec_constants.h"

/* cgameExport_t (cg_public.h) */
#define CG_INIT 0
#define CG_SHUTDOWN 1
#define CG_CONSOLE_COMMAND 2
#define CG_DRAW_ACTIVE_FRAME 3
#define CG_CROSSHAIR_PLAYER 4
#define CG_LAST_ATTACKER 5
#define CG_KEY_EVENT 6
#define CG_MOUSE_EVENT 7
#define CG_EVENT_HANDLING 8

#define ET_GENERAL 0
#define ET_PLAYER 1
#define ET_EVENTS 13
#define RT_MODEL 0
#define RT_SPRITE 2
#define CS_SERVERINFO 0
#define CS_LEVEL_START_TIME 21
#define MAX_CONFIGSTRINGS 1024
#define DEFAULT_VIEWHEIGHT 26
#define STAT_TICK 8 /* spec S1a pin: ps.stats[8] = game tick */
#define STAT_ZONE 9 /* spec S5 pin: ps.stats[9] = active zone */

static void CGInit(int serverMessageNum, int serverCommandSequence,
				   int clientNum);
static void CGDrawActiveFrame(int serverTime);

int vmMain(int command, int arg0, int arg1, int arg2, int arg3,
		   int arg4, int arg5, int arg6, int arg7, int arg8,
		   int arg9, int arg10, int arg11) {
	(void)arg3; (void)arg4; (void)arg5; (void)arg6; (void)arg7;
	(void)arg8; (void)arg9; (void)arg10; (void)arg11;
	switch (command) {
	case CG_INIT:
		CGInit(arg0, arg1, arg2);
		return 0;
	case CG_SHUTDOWN:
		return 0;
	case CG_CONSOLE_COMMAND:
		return 0;
	case CG_DRAW_ACTIVE_FRAME:
		CGDrawActiveFrame(arg0);
		(void)arg1; (void)arg2;
		return 0;
	case CG_CROSSHAIR_PLAYER:
	case CG_LAST_ATTACKER:
		return -1;
	case CG_KEY_EVENT:
	case CG_MOUSE_EVENT:
	case CG_EVENT_HANDLING:
		return 0;
	default:
		trap_Print("stressrail cgame: unknown vmMain command\n");
		return -1;
	}
}

/* ------------------------------------------------------------------ */
/* Globals                                                             */
/* ------------------------------------------------------------------ */

static int clientNum;
static glconfig_t glconfig;
static gameState_t gameState;
static int levelStartTime;
static int haveLevelStart;

static int moverModel, grenadeModel, rocketModel;
static int bounceSound, launchSound, explosionSound, tracerSound;
static int charsetShader;
static int smokeShader;

static snapshot_t curSnapshot;
static snapshot_t prevSnapshot;
static int haveCurSnapshot;
static int havePrevSnapshot;
static int lastSnapshotNum;
static int lastServerCommandSeq;
static int checkpointsPrinted;	/* bitmask over checkpoint index */
static unsigned int lastCheckpointHash;
static int haveCheckpointHash;

/* Local particles (S2 pin, reconciled to one scheme): ring
 * pool, capacity clamp(stress_particles, 0, 2048), oldest
 * overwritten. Times are tick milliseconds (snapshot tick *
 * 50); alive on [birthMs, birthMs + lifeMs). The checkpoint
 * count is taken before the current frame's trail spawns and
 * after the current snapshot's explosion spawns. */
#define MAX_PARTICLES 2048
typedef struct {
	vec3_t origin;
	vec3_t velocity;
	int birthMs;
	int lifeMs;
	float size;
	int active;
} particle_t;
static particle_t particles[MAX_PARTICLES];
static int particleCursor;
static int frameCount;	/* drawn frames completed, from 0 */

/* Tracer beams (S3 pin, reconciled to the Rust scheme): stored
 * in event order, expired beams pruned on insert, birth in tick
 * milliseconds (snapshot tick * 50), alive on
 * [birthMs, birthMs + 100). Start is the turret origin looked up
 * in the same snapshot by class order (eventParm-th turret-class
 * entity); if absent, no beam (the tracer sound still plays). */
#define MAX_BEAMS 256
typedef struct {
	vec3_t start;
	vec3_t end;
	int birthMs;
} beam_t;
static beam_t beams[MAX_BEAMS];
static int beamCount;

/* cvars read once at CG_INIT (spec) */
static vmCvar_t cv_particles;
static int particleBudget;

/* ------------------------------------------------------------------ */
/* Helpers (own libc surface)                                          */
/* ------------------------------------------------------------------ */

/* memset/memcpy are trap symbols (-101/-102 in the generated
 * syscall table), not local code. */
void *memset(void *dest, int c, int count);
void *memcpy(void *dest, const void *src, int count);

static int StrEqN(const char *a, const char *b, int n) {
	int i;
	for (i = 0; i < n; i++) {
		char ca = a[i], cb = b[i];
		if (ca >= 'A' && ca <= 'Z') ca = (char)(ca - 'A' + 'a');
		if (cb >= 'A' && cb <= 'Z') cb = (char)(cb - 'A' + 'a');
		if (ca != cb) return 0;
	}
	return 1;
}

static int StrLen(const char *s) {
	int n = 0;
	while (s[n]) n++;
	return n;
}

static void BufCat(char *buf, int size, int *pos, const char *text) {
	int i = 0;
	while (text[i] && *pos < size - 1) buf[(*pos)++] = text[i++];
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

static const char *ConfigString(int index) {
	if (index < 0 || index >= MAX_CONFIGSTRINGS) return "";
	return gameState.stringData + gameState.stringOffsets[index];
}

/* Info_ValueForKey, simplified for engine-maintained info strings. */
static void InfoValue(const char *info, const char *key,
					  char *out, int outSize) {
	int i = 0, keyLen = StrLen(key);
	out[0] = 0;
	if (info[i] == '\\') i++;
	while (info[i]) {
		int start = i, len, vstart, vlen, j;
		while (info[i] && info[i] != '\\') i++;
		len = i - start;
		if (!info[i]) return;
		i++;
		vstart = i;
		while (info[i] && info[i] != '\\') i++;
		vlen = i - vstart;
		if (len == keyLen && StrEqN(info + start, key, len)) {
			for (j = 0; j < vlen && j < outSize - 1; j++) {
				out[j] = info[vstart + j];
			}
			out[j] = 0;
			return;
		}
		if (info[i] == '\\') i++;
	}
}

static int ParseInt(const char *s) {
	int sign = 1, value = 0, i = 0;
	if (s[i] == '-') { sign = -1; i++; }
	while (s[i] >= '0' && s[i] <= '9') {
		value = value * 10 + (s[i] - '0');
		i++;
	}
	return sign * value;
}

/* ------------------------------------------------------------------ */
/* Init: media registration in spec order                              */
/* ------------------------------------------------------------------ */

static void CGInit(int serverMessageNum, int serverCommandSequence,
				   int initClientNum) {
	char mapname[64];
	char mapPath[64];
	int pos;
	const char *levelStart;

	clientNum = initClientNum;
	haveCurSnapshot = 0;
	havePrevSnapshot = 0;
	lastSnapshotNum = serverMessageNum;
	lastServerCommandSeq = serverCommandSequence;
	checkpointsPrinted = 0;
	haveCheckpointHash = 0;
	particleCursor = 0;
	beamCount = 0;
	frameCount = 0;
	memset(particles, 0, sizeof(particles));
	memset(beams, 0, sizeof(beams));

	trap_Cvar_Register(&cv_particles, "stress_particles", "2048", 0);
	particleBudget = cv_particles.integer;
	if (particleBudget < 0) particleBudget = 0;
	if (particleBudget > STRESS_PARTICLES_DEFAULT)
		particleBudget = STRESS_PARTICLES_DEFAULT;

	trap_GetGlconfig(&glconfig);
	trap_GetGameState(&gameState);
	InfoValue(ConfigString(CS_SERVERINFO), "mapname",
			  mapname, sizeof(mapname));
	pos = 0; mapPath[0] = 0;
	BufCat(mapPath, sizeof(mapPath), &pos, "maps/");
	BufCat(mapPath, sizeof(mapPath), &pos, mapname);
	BufCat(mapPath, sizeof(mapPath), &pos, ".bsp");
	trap_CM_LoadMap(mapPath);
	trap_R_LoadWorldMap(mapPath);

	levelStart = ConfigString(CS_LEVEL_START_TIME);
	haveLevelStart = levelStart[0] != 0;
	levelStartTime = ParseInt(levelStart);

	/* Spec order: mover, grenade, rocket models; bounce, launch,
	 * explosion, tracer sounds. HUD charset after. */
	moverModel = trap_R_RegisterModel("models/players/sarge/lower.md3");
	grenadeModel = trap_R_RegisterModel("models/ammo/grenade1.md3");
	rocketModel = trap_R_RegisterModel("models/ammo/rocket/rocket.md3");
	bounceSound = trap_S_RegisterSound(
		"sound/weapons/grenade/hgrenb1a.wav", 0);
	launchSound = trap_S_RegisterSound(
		"sound/weapons/grenade/grenlf1a.wav", 0);
	explosionSound = trap_S_RegisterSound(
		"sound/weapons/rocket/rocklx1a.wav", 0);
	tracerSound = trap_S_RegisterSound(
		"sound/weapons/machinegun/machgf1b.wav", 0);
	smokeShader = trap_R_RegisterShader("smokePuff");
	charsetShader = trap_R_RegisterShader("gfx/2d/bigchars");

	{
		char buf[128];
		pos = 0; buf[0] = 0;
		BufCat(buf, sizeof(buf), &pos, "stressrail cgame: initialized for ");
		BufCat(buf, sizeof(buf), &pos, mapPath);
		BufCat(buf, sizeof(buf), &pos, ", client ");
		BufInt(buf, sizeof(buf), &pos, clientNum);
		BufCat(buf, sizeof(buf), &pos, "\n");
		trap_Print(buf);
	}
}

/* ------------------------------------------------------------------ */
/* Snapshots and checkpoint checksum                                   */
/* ------------------------------------------------------------------ */

static int SnapshotTick(void) {
	/* Spec S1a pin: qagame carries the tick in ps.stats[8]. */
	if (!haveCurSnapshot) return -1;
	return curSnapshot.ps.stats[STAT_TICK];
}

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

static int Quantize(float coord) {
	/* Round half away from zero. The QVM float->int cast rounds to
	 * nearest in this engine, so truncating via cast would double
	 * round; floor/ceil traps give the exact integer first. */
	float v = coord * STRESS_CHECKSUM_QUANTUM;
	return (int)(v >= 0.0f ? floor(v + 0.5f) : ceil(v - 0.5f));
}

static int ParticleNowMs(void) {
	int tick = SnapshotTick();
	return (tick < 0 ? 0 : tick) * STRESS_TICK_MS;
}

static int ParticlesAlive(void) {
	int now = ParticleNowMs();
	int i, alive = 0;
	for (i = 0; i < particleBudget; i++) {
		if (particles[i].active && now >= particles[i].birthMs
			&& now < particles[i].birthMs + particles[i].lifeMs) {
			alive++;
		}
	}
	return alive;
}

static void SpawnParticle(const vec3_t origin, const vec3_t velocity,
						  int lifeMs, float size) {
	particle_t *part;
	int axis;
	if (particleBudget <= 0) return;
	part = &particles[particleCursor];
	particleCursor = (particleCursor + 1) % particleBudget;
	for (axis = 0; axis < 3; axis++) {
		part->origin[axis] = origin[axis];
		part->velocity[axis] = velocity[axis];
	}
	part->birthMs = ParticleNowMs();
	part->lifeMs = lifeMs;
	part->size = size;
	part->active = 1;
}

/* Explosion burst (S2 pin): 24 smoke particles, life 500 ms,
 * size 16, velocity from one xorshift step over
 * number*374761393 + frameCount*668265263 + index*2246822519
 * (wrapping u32), components ((byte/255) - 0.5) * 160 x/y and
 * (byte/255) * 120 z, bytes low to high. */
static void SpawnExplosionParticles(entityState_t *state) {
	int i;
	for (i = 0; i < 24; i++) {
		unsigned int h = (unsigned int)state->number * 374761393u
			+ (unsigned int)frameCount * 668265263u
			+ (unsigned int)i * 2246822519u;
		vec3_t velocity;
		h ^= h << 13; h ^= h >> 17; h ^= h << 5;
		velocity[0] = ((float)(h & 255u) / 255.0f - 0.5f) * 160.0f;
		velocity[1] = ((float)((h >> 8) & 255u) / 255.0f - 0.5f)
			* 160.0f;
		velocity[2] = (float)((h >> 16) & 255u) / 255.0f * 120.0f;
		SpawnParticle(state->origin, velocity, 500, 16.0f);
	}
}

static void AnglesToAxis(const vec3_t angles, vec3_t axis[3]);

/* Billboard smoke quads (S2 pin): corners origin +/-
 * viewaxis[1]*size +/- viewaxis[2]*size, position advanced by
 * velocity * age, alpha fading linearly to 0 over life. View
 * angles are yaw/pitch 0 by spec, so the axis is constant. */
static void AddParticlesToScene(void) {
	static const float corners[4][2] = {
		{ -1.0f, -1.0f }, { 1.0f, -1.0f },
		{ 1.0f, 1.0f }, { -1.0f, 1.0f }
	};
	vec3_t viewAngles, axis[3];
	int now = ParticleNowMs();
	int i, v, axisI;
	if (!smokeShader) return;
	/* S5: billboard axis follows snapshot view yaw, else smoke
	 * quads are edge-on in the northbound zones. */
	viewAngles[0] = 0.0f;
	viewAngles[1] = curSnapshot.ps.viewangles[1];
	viewAngles[2] = 0.0f;
	AnglesToAxis(viewAngles, axis);
	for (i = 0; i < particleBudget; i++) {
		particle_t *part = &particles[i];
		polyVert_t verts[4];
		vec3_t center;
		float ageS;
		unsigned char alpha;
		if (!part->active || now < part->birthMs
			|| now >= part->birthMs + part->lifeMs) {
			continue;
		}
		ageS = (float)(now - part->birthMs) / 1000.0f;
		for (axisI = 0; axisI < 3; axisI++) {
			center[axisI] = part->origin[axisI]
				+ part->velocity[axisI] * ageS;
		}
		/* floor trap: QVM float->int rounds to nearest, the
		 * Rust side truncates with `as u8` (S1a defect). */
		alpha = (unsigned char)(int)floor(
			(1.0f - ageS * 1000.0f / (float)part->lifeMs) * 255.0f);
		for (v = 0; v < 4; v++) {
			for (axisI = 0; axisI < 3; axisI++) {
				verts[v].xyz[axisI] = center[axisI]
					+ axis[1][axisI] * corners[v][0] * part->size
					+ axis[2][axisI] * corners[v][1] * part->size;
			}
			verts[v].st[0] = (corners[v][0] + 1.0f) * 0.5f;
			verts[v].st[1] = (1.0f - corners[v][1]) * 0.5f;
			verts[v].modulate[0] = 255;
			verts[v].modulate[1] = 255;
			verts[v].modulate[2] = 255;
			verts[v].modulate[3] = alpha;
		}
		trap_R_AddPolyToScene(smokeShader, 4, verts);
	}
}

static void MaybePrintCheckpoint(void) {
	int tick = SnapshotTick();
	int i, count;
	unsigned int hash;
	char buf[160];
	int pos = 0;

	/* S2 pin: emit at the first snapshot at or after the
	 * checkpoint tick, labeled with the checkpoint tick; hash,
	 * entities, and particles are from that snapshot. Snapshot
	 * cadence is ~10 Hz and its phase can skip the exact tick
	 * (tick 150 never reached cgame in-engine), so exact-tick
	 * emission loses checkpoints nondeterministically. */
	for (i = 0; i < 5; i++) {
		int checkpointTick = STRESS_CHECKPOINT_TICKS[i];
		if (tick < checkpointTick) continue;
		if (checkpointsPrinted & (1 << i)) continue;
		checkpointsPrinted |= 1 << i;

		count = curSnapshot.numEntities;
		if (count < 0) count = 0;
		if (count > 256) count = 256;
		hash = 2166136261u;
		hash = HashI32(hash, count);
		{
			int e, axis;
			for (e = 0; e < count; e++) {
				entityState_t *state = &curSnapshot.entities[e];
				hash = HashI32(hash, state->number);
				hash = HashI32(hash, state->generic1);
				for (axis = 0; axis < 3; axis++) {
					hash = HashI32(hash, Quantize(state->origin[axis]));
				}
			}
		}
		lastCheckpointHash = hash;
		haveCheckpointHash = 1;

		buf[0] = 0;
		BufCat(buf, sizeof(buf), &pos, "STRESS_CG_CHECKPOINT tick=");
		BufInt(buf, sizeof(buf), &pos, checkpointTick);
		BufCat(buf, sizeof(buf), &pos, " entities=");
		BufInt(buf, sizeof(buf), &pos, count);
		BufCat(buf, sizeof(buf), &pos, " particles=");
		BufInt(buf, sizeof(buf), &pos, ParticlesAlive());
		BufCat(buf, sizeof(buf), &pos, " hash=");
		BufHex8(buf, sizeof(buf), &pos, hash);
		BufCat(buf, sizeof(buf), &pos, "\n");
		trap_Print(buf);

		/* Checkpoint screenshot for the parity harness (spec). */
		pos = 0; buf[0] = 0;
		BufCat(buf, sizeof(buf), &pos,
			   "screenshotJPEG stress-checkpoint-");
		BufInt(buf, sizeof(buf), &pos, checkpointTick);
		BufCat(buf, sizeof(buf), &pos, "\n");
		trap_SendConsoleCommand(buf);
	}
}

static void HandleEvent(entityState_t *state);

static void UpdateSnapshots(void) {
	int snapshotNum, snapshotTime, n;
	trap_GetCurrentSnapshotNumber(&snapshotNum, &snapshotTime);
	if (snapshotNum == lastSnapshotNum && haveCurSnapshot) return;
	/* S2 pin: walk every snapshot since the last draw, not just
	 * the latest. Under rocket-zone load the client can fall
	 * behind and several snapshots arrive between draws; fetching
	 * only the latest silently skipped the tick-150 checkpoint
	 * snapshot in-engine. Events are handled once per snapshot,
	 * before that snapshot's checkpoint print, so explosion
	 * particles count in its particle total. */
	for (n = lastSnapshotNum + 1; n <= snapshotNum; n++) {
		int e, count;
		if (haveCurSnapshot) {
			prevSnapshot = curSnapshot;
			havePrevSnapshot = 1;
		}
		if (!trap_GetSnapshot(n, &curSnapshot)) {
			continue;
		}
		lastSnapshotNum = n;
		haveCurSnapshot = 1;
		count = curSnapshot.numEntities;
		if (count > 256) count = 256;
		if (count < 0) count = 0;
		for (e = 0; e < count; e++) {
			if (curSnapshot.entities[e].eType >= ET_EVENTS) {
				HandleEvent(&curSnapshot.entities[e]);
			}
		}
		while (lastServerCommandSeq
			   < curSnapshot.serverCommandSequence) {
			lastServerCommandSeq++;
			trap_GetServerCommand(lastServerCommandSeq);
		}
		MaybePrintCheckpoint();
	}
	if (!haveCurSnapshot) {
		havePrevSnapshot = 0;
	}
}

static const entityState_t *PrevEntity(int number) {
	int i, count = prevSnapshot.numEntities;
	if (!havePrevSnapshot) return 0;
	if (count > 256) count = 256;
	for (i = 0; i < count; i++) {
		if (prevSnapshot.entities[i].number == number) {
			return &prevSnapshot.entities[i];
		}
	}
	return 0;
}

/* ------------------------------------------------------------------ */
/* Scene                                                               */
/* ------------------------------------------------------------------ */

/* q_math.c AnglesToAxis operation order, sin/cos via traps. */
static void AnglesToAxis(const vec3_t angles, vec3_t axis[3]) {
	float angle, sy, cy, sp, cp, sr, cr;
	float forward[3], right[3], up[3];
	angle = angles[1] * (3.14159265358979323846f * 2.0f / 360.0f);
	sy = sin(angle); cy = cos(angle);
	angle = angles[0] * (3.14159265358979323846f * 2.0f / 360.0f);
	sp = sin(angle); cp = cos(angle);
	angle = angles[2] * (3.14159265358979323846f * 2.0f / 360.0f);
	sr = sin(angle); cr = cos(angle);
	forward[0] = cp * cy; forward[1] = cp * sy; forward[2] = -sp;
	right[0] = -sr * sp * cy + -cr * -sy;
	right[1] = -sr * sp * sy + -cr * cy;
	right[2] = -sr * cp;
	up[0] = cr * sp * cy + -sr * -sy;
	up[1] = cr * sp * sy + -sr * cy;
	up[2] = cr * cp;
	axis[0][0] = forward[0]; axis[0][1] = forward[1]; axis[0][2] = forward[2];
	axis[1][0] = 0.0f - right[0];
	axis[1][1] = 0.0f - right[1];
	axis[1][2] = 0.0f - right[2];
	axis[2][0] = up[0]; axis[2][1] = up[1]; axis[2][2] = up[2];
}

static int ModelForClass(int classTag) {
	switch (classTag) {
	case STRESS_CLASS_MOVER: return moverModel;
	case STRESS_CLASS_GRENADE: return grenadeModel;
	case STRESS_CLASS_ROCKET:
	case STRESS_CLASS_TURRET:
	case STRESS_CLASS_VISIBLE: return rocketModel;
	default: return 0;
	}
}

static void HandleEvent(entityState_t *state) {
	int event = state->eType - ET_EVENTS;
	int sound = 0;
	vec3_t origin;
	origin[0] = state->origin[0];
	origin[1] = state->origin[1];
	origin[2] = state->origin[2];
	switch (event) {
	case STRESS_EV_EXPLOSION: sound = explosionSound; break;
	case STRESS_EV_BOUNCE: sound = bounceSound; break;
	case STRESS_EV_TRACER: sound = tracerSound; break;
	case STRESS_EV_LAUNCH: sound = launchSound; break;
	default: break;
	}
	/* S2 pin (reconciled): event sounds are uncapped, played
	 * in snapshot entity order. */
	if (sound) {
		trap_S_StartSound(origin, state->number, 0, sound);
	}
	if (event == STRESS_EV_EXPLOSION) {
		SpawnExplosionParticles(state);
	}
	if (event == STRESS_EV_TRACER) {
		/* S3 pin (reconciled): start = eventParm-th
		 * turret-class entity in this snapshot, snapshot
		 * order; absent turret, no beam. Beams stored in
		 * event order, expired pruned on insert. */
		int e, count = curSnapshot.numEntities, seen = 0;
		if (count > 256) count = 256;
		if (count < 0) count = 0;
		for (e = 0; e < count; e++) {
			entityState_t *turret = &curSnapshot.entities[e];
			beam_t *beam;
			int axis, now, w, r;
			if (turret->eType != ET_GENERAL
			    || turret->generic1 != STRESS_CLASS_TURRET)
				continue;
			if (seen++ != state->eventParm) continue;
			now = ParticleNowMs();
			for (w = 0, r = 0; r < beamCount; r++) {
				if (now < beams[r].birthMs + 100)
					beams[w++] = beams[r];
			}
			beamCount = w;
			if (beamCount < MAX_BEAMS) {
				beam = &beams[beamCount++];
				for (axis = 0; axis < 3; axis++) {
					beam->start[axis] = turret->origin[axis];
					beam->end[axis] = state->origin[axis];
				}
				beam->birthMs = now;
			}
			break;
		}
	}
}

/* Stress-room particle flood (S3 pin, reconciled to the Rust
 * scheme): while the snapshot contains any visible-class
 * entity, spawn 128 particles per rendered frame into the same
 * ring pool, after the entity loop (checkpoint count excludes
 * this frame's flood spawns). Position from one xorshift step
 * over frameCount*668265263 + k*2246822519 + 2654435769
 * (wrapping u32), bytes low to high, volume center (zone 4
 * center, 128), extents x +/-440, y +/-330, z +/-96 as
 * ((byte/255) - 0.5) * extent*2. Velocity (0, 0, -32), life
 * 2000 ms, size 16, birth at snapshot tick milliseconds. */
static void SpawnParticleFlood(void) {
	int e, count = curSnapshot.numEntities;
	int i, present = 0;
	if (count > 256) count = 256;
	if (count < 0) count = 0;
	for (e = 0; e < count; e++) {
		if (curSnapshot.entities[e].eType == ET_GENERAL
		    && curSnapshot.entities[e].generic1
			== STRESS_CLASS_VISIBLE) {
			present = 1;
			break;
		}
	}
	if (!present) return;
	for (i = 0; i < 128; i++) {
		unsigned int h = (unsigned int)frameCount * 668265263u
			+ (unsigned int)i * 2246822519u + 2654435769u;
		vec3_t origin, velocity;
		h ^= h << 13; h ^= h >> 17; h ^= h << 5;
		origin[0] = (float)STRESS_ZONE_CENTERS_X[4]
			+ ((float)(h & 255u) / 255.0f - 0.5f) * 880.0f;
		origin[1] = (float)STRESS_ZONE_CENTERS_Y[4]
			+ ((float)((h >> 8) & 255u) / 255.0f - 0.5f) * 660.0f;
		origin[2] = 128.0f
			+ ((float)((h >> 16) & 255u) / 255.0f - 0.5f)
			* 192.0f;
		velocity[0] = 0.0f;
		velocity[1] = 0.0f;
		velocity[2] = -32.0f;
		SpawnParticle(origin, velocity, 2000, 16.0f);
	}
}

/* Tracer beam quads (S3 pin, S6 visual pin): smoke-shader
 * quads start to end, half-width 3.5 along viewaxis[2] (up
 * at pitch 0, any yaw), modulate (255, 220, 120); S5's
 * half-width 2 read as thin flashing lines in the recording,
 * so the beam is widened/brightened, life unchanged,
 * alpha fading linearly over the 100 ms life (truncating via
 * the floor trap). Vertices (start,-), (start,+), (end,+),
 * (end,-); st ((sign+1)/2, 0). Alive on
 * [birthMs, birthMs + 100) in tick ms, drawn in event order. */
static void AddBeamsToScene(void) {
	static const vec3_t zeroAngles = { 0.0f, 0.0f, 0.0f };
	vec3_t axis[3];
	int now = ParticleNowMs();
	int i, v, a;
	if (!smokeShader) return;
	AnglesToAxis(zeroAngles, axis);
	for (i = 0; i < beamCount; i++) {
		beam_t *beam = &beams[i];
		polyVert_t verts[4];
		int alpha;
		if (now < beam->birthMs || now >= beam->birthMs + 100)
			continue;
		alpha = (int)floor((1.0f - (float)(now - beam->birthMs)
			/ 100.0f) * 255.0f);
		for (v = 0; v < 4; v++) {
			float *base = (v < 2) ? beam->start : beam->end;
			float sign = (v == 0 || v == 3) ? -1.0f : 1.0f;
			for (a = 0; a < 3; a++) {
				verts[v].xyz[a] = base[a]
					+ axis[2][a] * sign * 3.5f;
			}
			verts[v].st[0] = (sign + 1.0f) * 0.5f;
			verts[v].st[1] = 0.0f;
			verts[v].modulate[0] = 255;
			verts[v].modulate[1] = 220;
			verts[v].modulate[2] = 120;
			verts[v].modulate[3] = (unsigned char)alpha;
		}
		trap_R_AddPolyToScene(smokeShader, 4, verts);
	}
}

static void AddEntitiesToScene(float lerpFrac) {
	int i, count = curSnapshot.numEntities;
	if (count > 256) count = 256;
	if (count < 0) count = 0;
	for (i = 0; i < count; i++) {
		entityState_t *state = &curSnapshot.entities[i];
		vec3_t origin;
		int axis, model;
		refEntity_t re;

		if (state->eType >= ET_EVENTS) continue; /* handled per snapshot */
		if (state->eType != ET_GENERAL) continue;	/* own player etc. */
		model = ModelForClass(state->generic1);
		if (!model) continue;

		for (axis = 0; axis < 3; axis++) origin[axis] = state->origin[axis];
		if (lerpFrac < 1.0f) {
			const entityState_t *prev = PrevEntity(state->number);
			if (prev) {
				for (axis = 0; axis < 3; axis++) {
					origin[axis] = prev->origin[axis]
						+ (state->origin[axis] - prev->origin[axis])
						* lerpFrac;
				}
			}
		}

		memset(&re, 0, sizeof(re));
		re.reType = RT_MODEL;
		re.hModel = model;
		for (axis = 0; axis < 3; axis++) {
			re.origin[axis] = origin[axis];
			re.oldorigin[axis] = origin[axis];
			re.lightingOrigin[axis] = origin[axis];
		}
		AnglesToAxis(state->angles, re.axis);
		re.shaderRGBA[0] = 255;
		re.shaderRGBA[1] = 255;
		re.shaderRGBA[2] = 255;
		re.shaderRGBA[3] = 255;
		trap_R_AddRefEntityToScene(&re);

		if (state->generic1 == STRESS_CLASS_ROCKET) {
			/* S2 pin: one smoke trail particle per rocket per
			 * rendered frame at the interpolated origin, life
			 * 1000 ms, size 12, zero velocity; plus a dynamic
			 * light, radius/intensity 128, color 1.0/0.6/0.3
			 * (spec). Presentation only. */
			vec3_t zero;
			zero[0] = zero[1] = zero[2] = 0.0f;
			SpawnParticle(origin, zero, 1000, 12.0f);
			trap_R_AddLightToScene(origin, 128.0f, 1.0f, 0.6f, 0.3f);
		}
	}
}

/* ------------------------------------------------------------------ */
/* HUD: one line, zone name + tick, checkpoint hash after checkpoints  */
/* ------------------------------------------------------------------ */

static void DrawString640(float x, float y, const char *text) {
	int i;
	float scaleX = glconfig.vidWidth / 640.0f;
	float scaleY = glconfig.vidHeight / 480.0f;
	if (!charsetShader) return;
	for (i = 0; text[i]; i++) {
		int ch = text[i] & 255;
		int row, col;
		if (ch == ' ') continue;
		row = ch >> 4;
		col = ch & 15;
		trap_R_DrawStretchPic((x + (float)i * 16.0f) * scaleX, y * scaleY,
							  16.0f * scaleX, 16.0f * scaleY,
							  col * 0.0625f, row * 0.0625f,
							  (col + 1) * 0.0625f, (row + 1) * 0.0625f,
							  charsetShader);
	}
}

static void DrawHUD(void) {
	static const char *zoneNames[5] = {
		"MOVERS", "GRENADES", "ROCKETS", "TURRETS", "STRESS"
	};
	float color[4];
	char buf[128];
	int pos = 0, tick = SnapshotTick();
	/* S5 pin: qagame publishes active zone in ps.stats[9];
	 * HUD text takes the zone color (spec.json). */
	int zone = curSnapshot.ps.stats[STAT_ZONE];
	if (zone < 0) zone = 0;
	if (zone > 4) zone = 4;
	color[0] = STRESS_ZONE_COLORS_RGB[zone][0];
	color[1] = STRESS_ZONE_COLORS_RGB[zone][1];
	color[2] = STRESS_ZONE_COLORS_RGB[zone][2];
	color[3] = 1.0f;
	trap_R_SetColor(color);
	buf[0] = 0;
	BufCat(buf, sizeof(buf), &pos, zoneNames[zone]);
	BufCat(buf, sizeof(buf), &pos, " TICK ");
	BufInt(buf, sizeof(buf), &pos,
		tick < 0 ? 0 : (tick > STRESS_RUN_TICKS ? STRESS_RUN_TICKS : tick));
	if (haveCheckpointHash) {
		BufCat(buf, sizeof(buf), &pos, " ");
		BufHex8(buf, sizeof(buf), &pos, lastCheckpointHash);
	}
	DrawString640(16.0f, 16.0f, buf);
	trap_R_SetColor(0);
}

/* ------------------------------------------------------------------ */
/* Draw                                                                */
/* ------------------------------------------------------------------ */

static void CGDrawActiveFrame(int serverTime) {
	refdef_t refdef;
	float lerpFrac;
	vec3_t viewAngles;

	UpdateSnapshots();
	if (!haveCurSnapshot) return;

	if (havePrevSnapshot
		&& curSnapshot.serverTime > prevSnapshot.serverTime) {
		lerpFrac = (float)(serverTime - prevSnapshot.serverTime)
			/ (float)(curSnapshot.serverTime - prevSnapshot.serverTime);
		lerpFrac = ClampF(lerpFrac, 0.0f, 1.0f);
	} else {
		lerpFrac = 1.0f;
	}

	trap_R_ClearScene();
	AddEntitiesToScene(lerpFrac);
	SpawnParticleFlood();
	AddParticlesToScene();
	AddBeamsToScene();
	frameCount++;

	memset(&refdef, 0, sizeof(refdef));
	refdef.x = 0;
	refdef.y = 0;
	refdef.width = glconfig.vidWidth;
	refdef.height = glconfig.vidHeight;
	refdef.fov_x = 90.0f;
	refdef.fov_y = (2.0f * atan2((float)glconfig.vidHeight,
								 (float)glconfig.vidWidth) * 180.0f)
		/ 3.14159265358979323846f;
	/* Rail camera (S5 pin): origin and yaw interpolated between
	 * prev/cur snapshot playerState with the entity lerp
	 * fraction, so the 90-degree turn at a zone boundary sweeps
	 * over one snapshot interval instead of snapping; pitch/roll
	 * 0, no prediction. Yaw delta wraps to [-180, 180]. */
	{
		int axis;
		float yawDelta;
		for (axis = 0; axis < 3; axis++) {
			float from = havePrevSnapshot
				? prevSnapshot.ps.origin[axis]
				: curSnapshot.ps.origin[axis];
			refdef.vieworg[axis] = from
				+ (curSnapshot.ps.origin[axis] - from) * lerpFrac;
		}
		refdef.vieworg[2] += curSnapshot.ps.viewheight
			? curSnapshot.ps.viewheight : DEFAULT_VIEWHEIGHT;
		yawDelta = curSnapshot.ps.viewangles[1]
			- (havePrevSnapshot ? prevSnapshot.ps.viewangles[1]
					    : curSnapshot.ps.viewangles[1]);
		if (yawDelta > 180.0f) yawDelta -= 360.0f;
		if (yawDelta < -180.0f) yawDelta += 360.0f;
		viewAngles[0] = 0.0f;
		viewAngles[1] = (havePrevSnapshot
			? prevSnapshot.ps.viewangles[1]
			: curSnapshot.ps.viewangles[1])
			+ yawDelta * lerpFrac;
		viewAngles[2] = 0.0f;
	}
	AnglesToAxis(viewAngles, refdef.viewaxis);
	/* Spec pin: shader time from tick, not serverTime, whose
	 * loading offset varies between variants. */
	refdef.time = SnapshotTick() * STRESS_TICK_MS;
	memcpy(refdef.areamask, curSnapshot.areamask,
		   sizeof(refdef.areamask));
	trap_R_RenderScene(&refdef);
	DrawHUD();
}
