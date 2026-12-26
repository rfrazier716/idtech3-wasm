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
 * cgame checkpoint checksum + screenshot command. Stubbed at the
 * marked boundary: rocket trails/dynamic lights (S2), explosion
 * particles and tracer beams (S2/S3), stress-room particle flood
 * (S3, alive count prints 0 until then).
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
typedef struct polyVert_s polyVert_t;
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
#define CS_SERVERINFO 0
#define CS_LEVEL_START_TIME 21
#define MAX_CONFIGSTRINGS 1024
#define DEFAULT_VIEWHEIGHT 26
#define STAT_TICK 8 /* spec S1a pin: ps.stats[8] = game tick */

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

static snapshot_t curSnapshot;
static snapshot_t prevSnapshot;
static int haveCurSnapshot;
static int havePrevSnapshot;
static int lastSnapshotNum;
static int lastServerCommandSeq;
static int checkpointsPrinted;	/* bitmask over checkpoint index */
static unsigned int lastCheckpointHash;
static int haveCheckpointHash;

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

	trap_Cvar_Register(&cv_particles, "stress_particles", "2048", 0);
	particleBudget = cv_particles.integer;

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
	(void)particleBudget;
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

/* STUB (S3): particle flood alive count. The ring pool lands with
 * the stress room; until then the count is honestly 0 in both
 * implementations. */
static int ParticlesAlive(void) {
	return 0;
}

static void MaybePrintCheckpoint(void) {
	int tick = SnapshotTick();
	int i, count;
	unsigned int hash;
	char buf[160];
	int pos = 0;

	for (i = 0; i < 5; i++) {
		if (tick != STRESS_CHECKPOINT_TICKS[i]) continue;
		if (checkpointsPrinted & (1 << i)) return;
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
		BufInt(buf, sizeof(buf), &pos, tick);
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
		BufInt(buf, sizeof(buf), &pos, tick);
		BufCat(buf, sizeof(buf), &pos, "\n");
		trap_SendConsoleCommand(buf);
		return;
	}
}

static void UpdateSnapshots(void) {
	int snapshotNum, snapshotTime;
	trap_GetCurrentSnapshotNumber(&snapshotNum, &snapshotTime);
	if (snapshotNum == lastSnapshotNum && haveCurSnapshot) return;
	if (haveCurSnapshot) {
		prevSnapshot = curSnapshot;
		havePrevSnapshot = 1;
	}
	if (!trap_GetSnapshot(snapshotNum, &curSnapshot)) {
		haveCurSnapshot = 0;
		havePrevSnapshot = 0;
		return;
	}
	lastSnapshotNum = snapshotNum;
	haveCurSnapshot = 1;
	while (lastServerCommandSeq < curSnapshot.serverCommandSequence) {
		lastServerCommandSeq++;
		trap_GetServerCommand(lastServerCommandSeq);
	}
	MaybePrintCheckpoint();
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
	if (sound) {
		trap_S_StartSound(origin, state->number, 0, sound);
	}
	/* STUB (S2/S3): explosion smoke particles, tracer beam. */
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

		if (state->eType >= ET_EVENTS) {
			HandleEvent(state);
			continue;
		}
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

		/* STUB (S2): rocket trail particle + dynamic light. */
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
	float white[4];
	char buf[128];
	int pos = 0, tick = SnapshotTick();
	/* floor trap, not a cast (QVM cast rounds to nearest; S1b) */
	int zone = (int)floor((curSnapshot.ps.origin[0] + 512.0f) / 1024.0f);
	if (zone < 0) zone = 0;
	if (zone > 4) zone = 4;
	white[0] = white[1] = white[2] = white[3] = 1.0f;
	trap_R_SetColor(white);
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

	memset(&refdef, 0, sizeof(refdef));
	refdef.x = 0;
	refdef.y = 0;
	refdef.width = glconfig.vidWidth;
	refdef.height = glconfig.vidHeight;
	refdef.fov_x = 90.0f;
	refdef.fov_y = (2.0f * atan2((float)glconfig.vidHeight,
								 (float)glconfig.vidWidth) * 180.0f)
		/ 3.14159265358979323846f;
	/* Rail camera: snapshot origin + view height, yaw/pitch 0,
	 * no prediction (spec). */
	refdef.vieworg[0] = curSnapshot.ps.origin[0];
	refdef.vieworg[1] = curSnapshot.ps.origin[1];
	refdef.vieworg[2] = curSnapshot.ps.origin[2]
		+ (curSnapshot.ps.viewheight ? curSnapshot.ps.viewheight
									 : DEFAULT_VIEWHEIGHT);
	viewAngles[0] = 0.0f;
	viewAngles[1] = 0.0f;
	viewAngles[2] = 0.0f;
	AnglesToAxis(viewAngles, refdef.viewaxis);
	/* Spec pin: shader time from tick, not serverTime, whose
	 * loading offset varies between variants. */
	refdef.time = SnapshotTick() * STRESS_TICK_MS;
	memcpy(refdef.areamask, curSnapshot.areamask,
		   sizeof(refdef.areamask));
	trap_R_RenderScene(&refdef);
	DrawHUD();
}
