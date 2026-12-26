/*
 * Generated shared struct types (C). Do not edit by hand.
 * Field definitions: the C header named on each type, harvested
 * by harness/checks/qvm-traps/gen_trap_table.py. Registry and
 * pinned sizes: trap_signatures.json (shared_types section).
 * Regenerate: python3 harness/checks/qvm-traps/gen_trap_table.py
 */
/*
 * Field lists are harvested from the C header named on each
 * type. Names carry a qvm_ prefix so this header can be
 * included beside the real headers, which is how
 * shared_types_assert.c proves the layouts match. Enum,
 * handle, and qboolean fields are int here with the original
 * C type kept as a comment.
 */
#ifndef VM_SHARED_TYPES_H
#define VM_SHARED_TYPES_H

#include <stddef.h>

typedef float qvm_vec3_t[3];

/* trajectory_t (engine/code/qcommon/q_shared.h), 36 bytes, full field coverage. */
typedef struct {
	int trType; /* trType_t */
	int trTime;
	int trDuration;
	qvm_vec3_t trBase; /* vec3_t */
	qvm_vec3_t trDelta; /* vec3_t */
} qvm_trajectory_t;
_Static_assert(sizeof(qvm_trajectory_t) == 36, "qvm_trajectory_t size");
_Static_assert(_Alignof(qvm_trajectory_t) == 4, "qvm_trajectory_t alignment");
_Static_assert(offsetof(qvm_trajectory_t, trType) == 0, "qvm_trajectory_t.trType offset");
_Static_assert(offsetof(qvm_trajectory_t, trTime) == 4, "qvm_trajectory_t.trTime offset");
_Static_assert(offsetof(qvm_trajectory_t, trDuration) == 8, "qvm_trajectory_t.trDuration offset");
_Static_assert(offsetof(qvm_trajectory_t, trBase) == 12, "qvm_trajectory_t.trBase offset");
_Static_assert(offsetof(qvm_trajectory_t, trDelta) == 24, "qvm_trajectory_t.trDelta offset");

/* cplane_t (engine/code/qcommon/q_shared.h), 20 bytes, full field coverage. */
typedef struct {
	qvm_vec3_t normal; /* vec3_t */
	float dist;
	unsigned char type; /* byte */
	unsigned char signbits; /* byte */
	unsigned char pad[2]; /* byte */
} qvm_cplane_t;
_Static_assert(sizeof(qvm_cplane_t) == 20, "qvm_cplane_t size");
_Static_assert(_Alignof(qvm_cplane_t) == 4, "qvm_cplane_t alignment");
_Static_assert(offsetof(qvm_cplane_t, normal) == 0, "qvm_cplane_t.normal offset");
_Static_assert(offsetof(qvm_cplane_t, dist) == 12, "qvm_cplane_t.dist offset");
_Static_assert(offsetof(qvm_cplane_t, type) == 16, "qvm_cplane_t.type offset");
_Static_assert(offsetof(qvm_cplane_t, signbits) == 17, "qvm_cplane_t.signbits offset");
_Static_assert(offsetof(qvm_cplane_t, pad) == 18, "qvm_cplane_t.pad offset");

/* entityState_t (engine/code/qcommon/q_shared.h), 208 bytes, full field coverage. */
typedef struct {
	int number;
	int eType;
	int eFlags;
	qvm_trajectory_t pos; /* trajectory_t */
	qvm_trajectory_t apos; /* trajectory_t */
	int time;
	int time2;
	qvm_vec3_t origin; /* vec3_t */
	qvm_vec3_t origin2; /* vec3_t */
	qvm_vec3_t angles; /* vec3_t */
	qvm_vec3_t angles2; /* vec3_t */
	int otherEntityNum;
	int otherEntityNum2;
	int groundEntityNum;
	int constantLight;
	int loopSound;
	int modelindex;
	int modelindex2;
	int clientNum;
	int frame;
	int solid;
	int event;
	int eventParm;
	int powerups;
	int weapon;
	int legsAnim;
	int torsoAnim;
	int generic1;
} qvm_entityState_t;
_Static_assert(sizeof(qvm_entityState_t) == 208, "qvm_entityState_t size");
_Static_assert(_Alignof(qvm_entityState_t) == 4, "qvm_entityState_t alignment");
_Static_assert(offsetof(qvm_entityState_t, number) == 0, "qvm_entityState_t.number offset");
_Static_assert(offsetof(qvm_entityState_t, eType) == 4, "qvm_entityState_t.eType offset");
_Static_assert(offsetof(qvm_entityState_t, eFlags) == 8, "qvm_entityState_t.eFlags offset");
_Static_assert(offsetof(qvm_entityState_t, pos) == 12, "qvm_entityState_t.pos offset");
_Static_assert(offsetof(qvm_entityState_t, apos) == 48, "qvm_entityState_t.apos offset");
_Static_assert(offsetof(qvm_entityState_t, time) == 84, "qvm_entityState_t.time offset");
_Static_assert(offsetof(qvm_entityState_t, time2) == 88, "qvm_entityState_t.time2 offset");
_Static_assert(offsetof(qvm_entityState_t, origin) == 92, "qvm_entityState_t.origin offset");
_Static_assert(offsetof(qvm_entityState_t, origin2) == 104, "qvm_entityState_t.origin2 offset");
_Static_assert(offsetof(qvm_entityState_t, angles) == 116, "qvm_entityState_t.angles offset");
_Static_assert(offsetof(qvm_entityState_t, angles2) == 128, "qvm_entityState_t.angles2 offset");
_Static_assert(offsetof(qvm_entityState_t, otherEntityNum) == 140, "qvm_entityState_t.otherEntityNum offset");
_Static_assert(offsetof(qvm_entityState_t, otherEntityNum2) == 144, "qvm_entityState_t.otherEntityNum2 offset");
_Static_assert(offsetof(qvm_entityState_t, groundEntityNum) == 148, "qvm_entityState_t.groundEntityNum offset");
_Static_assert(offsetof(qvm_entityState_t, constantLight) == 152, "qvm_entityState_t.constantLight offset");
_Static_assert(offsetof(qvm_entityState_t, loopSound) == 156, "qvm_entityState_t.loopSound offset");
_Static_assert(offsetof(qvm_entityState_t, modelindex) == 160, "qvm_entityState_t.modelindex offset");
_Static_assert(offsetof(qvm_entityState_t, modelindex2) == 164, "qvm_entityState_t.modelindex2 offset");
_Static_assert(offsetof(qvm_entityState_t, clientNum) == 168, "qvm_entityState_t.clientNum offset");
_Static_assert(offsetof(qvm_entityState_t, frame) == 172, "qvm_entityState_t.frame offset");
_Static_assert(offsetof(qvm_entityState_t, solid) == 176, "qvm_entityState_t.solid offset");
_Static_assert(offsetof(qvm_entityState_t, event) == 180, "qvm_entityState_t.event offset");
_Static_assert(offsetof(qvm_entityState_t, eventParm) == 184, "qvm_entityState_t.eventParm offset");
_Static_assert(offsetof(qvm_entityState_t, powerups) == 188, "qvm_entityState_t.powerups offset");
_Static_assert(offsetof(qvm_entityState_t, weapon) == 192, "qvm_entityState_t.weapon offset");
_Static_assert(offsetof(qvm_entityState_t, legsAnim) == 196, "qvm_entityState_t.legsAnim offset");
_Static_assert(offsetof(qvm_entityState_t, torsoAnim) == 200, "qvm_entityState_t.torsoAnim offset");
_Static_assert(offsetof(qvm_entityState_t, generic1) == 204, "qvm_entityState_t.generic1 offset");

/* playerState_t (engine/code/qcommon/q_shared.h), 468 bytes, full field coverage. */
typedef struct {
	int commandTime;
	int pm_type;
	int bobCycle;
	int pm_flags;
	int pm_time;
	qvm_vec3_t origin; /* vec3_t */
	qvm_vec3_t velocity; /* vec3_t */
	int weaponTime;
	int gravity;
	int speed;
	int delta_angles[3];
	int groundEntityNum;
	int legsTimer;
	int legsAnim;
	int torsoTimer;
	int torsoAnim;
	int movementDir;
	qvm_vec3_t grapplePoint; /* vec3_t */
	int eFlags;
	int eventSequence;
	int events[2];
	int eventParms[2];
	int externalEvent;
	int externalEventParm;
	int externalEventTime;
	int clientNum;
	int weapon;
	int weaponstate;
	qvm_vec3_t viewangles; /* vec3_t */
	int viewheight;
	int damageEvent;
	int damageYaw;
	int damagePitch;
	int damageCount;
	int stats[16];
	int persistant[16];
	int powerups[16];
	int ammo[16];
	int generic1;
	int loopSound;
	int jumppad_ent;
	int ping;
	int pmove_framecount;
	int jumppad_frame;
	int entityEventSequence;
} qvm_playerState_t;
_Static_assert(sizeof(qvm_playerState_t) == 468, "qvm_playerState_t size");
_Static_assert(_Alignof(qvm_playerState_t) == 4, "qvm_playerState_t alignment");
_Static_assert(offsetof(qvm_playerState_t, commandTime) == 0, "qvm_playerState_t.commandTime offset");
_Static_assert(offsetof(qvm_playerState_t, pm_type) == 4, "qvm_playerState_t.pm_type offset");
_Static_assert(offsetof(qvm_playerState_t, bobCycle) == 8, "qvm_playerState_t.bobCycle offset");
_Static_assert(offsetof(qvm_playerState_t, pm_flags) == 12, "qvm_playerState_t.pm_flags offset");
_Static_assert(offsetof(qvm_playerState_t, pm_time) == 16, "qvm_playerState_t.pm_time offset");
_Static_assert(offsetof(qvm_playerState_t, origin) == 20, "qvm_playerState_t.origin offset");
_Static_assert(offsetof(qvm_playerState_t, velocity) == 32, "qvm_playerState_t.velocity offset");
_Static_assert(offsetof(qvm_playerState_t, weaponTime) == 44, "qvm_playerState_t.weaponTime offset");
_Static_assert(offsetof(qvm_playerState_t, gravity) == 48, "qvm_playerState_t.gravity offset");
_Static_assert(offsetof(qvm_playerState_t, speed) == 52, "qvm_playerState_t.speed offset");
_Static_assert(offsetof(qvm_playerState_t, delta_angles) == 56, "qvm_playerState_t.delta_angles offset");
_Static_assert(offsetof(qvm_playerState_t, groundEntityNum) == 68, "qvm_playerState_t.groundEntityNum offset");
_Static_assert(offsetof(qvm_playerState_t, legsTimer) == 72, "qvm_playerState_t.legsTimer offset");
_Static_assert(offsetof(qvm_playerState_t, legsAnim) == 76, "qvm_playerState_t.legsAnim offset");
_Static_assert(offsetof(qvm_playerState_t, torsoTimer) == 80, "qvm_playerState_t.torsoTimer offset");
_Static_assert(offsetof(qvm_playerState_t, torsoAnim) == 84, "qvm_playerState_t.torsoAnim offset");
_Static_assert(offsetof(qvm_playerState_t, movementDir) == 88, "qvm_playerState_t.movementDir offset");
_Static_assert(offsetof(qvm_playerState_t, grapplePoint) == 92, "qvm_playerState_t.grapplePoint offset");
_Static_assert(offsetof(qvm_playerState_t, eFlags) == 104, "qvm_playerState_t.eFlags offset");
_Static_assert(offsetof(qvm_playerState_t, eventSequence) == 108, "qvm_playerState_t.eventSequence offset");
_Static_assert(offsetof(qvm_playerState_t, events) == 112, "qvm_playerState_t.events offset");
_Static_assert(offsetof(qvm_playerState_t, eventParms) == 120, "qvm_playerState_t.eventParms offset");
_Static_assert(offsetof(qvm_playerState_t, externalEvent) == 128, "qvm_playerState_t.externalEvent offset");
_Static_assert(offsetof(qvm_playerState_t, externalEventParm) == 132, "qvm_playerState_t.externalEventParm offset");
_Static_assert(offsetof(qvm_playerState_t, externalEventTime) == 136, "qvm_playerState_t.externalEventTime offset");
_Static_assert(offsetof(qvm_playerState_t, clientNum) == 140, "qvm_playerState_t.clientNum offset");
_Static_assert(offsetof(qvm_playerState_t, weapon) == 144, "qvm_playerState_t.weapon offset");
_Static_assert(offsetof(qvm_playerState_t, weaponstate) == 148, "qvm_playerState_t.weaponstate offset");
_Static_assert(offsetof(qvm_playerState_t, viewangles) == 152, "qvm_playerState_t.viewangles offset");
_Static_assert(offsetof(qvm_playerState_t, viewheight) == 164, "qvm_playerState_t.viewheight offset");
_Static_assert(offsetof(qvm_playerState_t, damageEvent) == 168, "qvm_playerState_t.damageEvent offset");
_Static_assert(offsetof(qvm_playerState_t, damageYaw) == 172, "qvm_playerState_t.damageYaw offset");
_Static_assert(offsetof(qvm_playerState_t, damagePitch) == 176, "qvm_playerState_t.damagePitch offset");
_Static_assert(offsetof(qvm_playerState_t, damageCount) == 180, "qvm_playerState_t.damageCount offset");
_Static_assert(offsetof(qvm_playerState_t, stats) == 184, "qvm_playerState_t.stats offset");
_Static_assert(offsetof(qvm_playerState_t, persistant) == 248, "qvm_playerState_t.persistant offset");
_Static_assert(offsetof(qvm_playerState_t, powerups) == 312, "qvm_playerState_t.powerups offset");
_Static_assert(offsetof(qvm_playerState_t, ammo) == 376, "qvm_playerState_t.ammo offset");
_Static_assert(offsetof(qvm_playerState_t, generic1) == 440, "qvm_playerState_t.generic1 offset");
_Static_assert(offsetof(qvm_playerState_t, loopSound) == 444, "qvm_playerState_t.loopSound offset");
_Static_assert(offsetof(qvm_playerState_t, jumppad_ent) == 448, "qvm_playerState_t.jumppad_ent offset");
_Static_assert(offsetof(qvm_playerState_t, ping) == 452, "qvm_playerState_t.ping offset");
_Static_assert(offsetof(qvm_playerState_t, pmove_framecount) == 456, "qvm_playerState_t.pmove_framecount offset");
_Static_assert(offsetof(qvm_playerState_t, jumppad_frame) == 460, "qvm_playerState_t.jumppad_frame offset");
_Static_assert(offsetof(qvm_playerState_t, entityEventSequence) == 464, "qvm_playerState_t.entityEventSequence offset");

/* usercmd_t (engine/code/qcommon/q_shared.h), 24 bytes, full field coverage. */
typedef struct {
	int serverTime;
	int angles[3];
	int buttons;
	unsigned char weapon; /* byte */
	signed char forwardmove;
	signed char rightmove;
	signed char upmove;
} qvm_usercmd_t;
_Static_assert(sizeof(qvm_usercmd_t) == 24, "qvm_usercmd_t size");
_Static_assert(_Alignof(qvm_usercmd_t) == 4, "qvm_usercmd_t alignment");
_Static_assert(offsetof(qvm_usercmd_t, serverTime) == 0, "qvm_usercmd_t.serverTime offset");
_Static_assert(offsetof(qvm_usercmd_t, angles) == 4, "qvm_usercmd_t.angles offset");
_Static_assert(offsetof(qvm_usercmd_t, buttons) == 16, "qvm_usercmd_t.buttons offset");
_Static_assert(offsetof(qvm_usercmd_t, weapon) == 20, "qvm_usercmd_t.weapon offset");
_Static_assert(offsetof(qvm_usercmd_t, forwardmove) == 21, "qvm_usercmd_t.forwardmove offset");
_Static_assert(offsetof(qvm_usercmd_t, rightmove) == 22, "qvm_usercmd_t.rightmove offset");
_Static_assert(offsetof(qvm_usercmd_t, upmove) == 23, "qvm_usercmd_t.upmove offset");

/* trace_t (engine/code/qcommon/q_shared.h), 56 bytes, full field coverage. */
typedef struct {
	int allsolid; /* qboolean */
	int startsolid; /* qboolean */
	float fraction;
	qvm_vec3_t endpos; /* vec3_t */
	qvm_cplane_t plane; /* cplane_t */
	int surfaceFlags;
	int contents;
	int entityNum;
} qvm_trace_t;
_Static_assert(sizeof(qvm_trace_t) == 56, "qvm_trace_t size");
_Static_assert(_Alignof(qvm_trace_t) == 4, "qvm_trace_t alignment");
_Static_assert(offsetof(qvm_trace_t, allsolid) == 0, "qvm_trace_t.allsolid offset");
_Static_assert(offsetof(qvm_trace_t, startsolid) == 4, "qvm_trace_t.startsolid offset");
_Static_assert(offsetof(qvm_trace_t, fraction) == 8, "qvm_trace_t.fraction offset");
_Static_assert(offsetof(qvm_trace_t, endpos) == 12, "qvm_trace_t.endpos offset");
_Static_assert(offsetof(qvm_trace_t, plane) == 24, "qvm_trace_t.plane offset");
_Static_assert(offsetof(qvm_trace_t, surfaceFlags) == 44, "qvm_trace_t.surfaceFlags offset");
_Static_assert(offsetof(qvm_trace_t, contents) == 48, "qvm_trace_t.contents offset");
_Static_assert(offsetof(qvm_trace_t, entityNum) == 52, "qvm_trace_t.entityNum offset");

/* vmCvar_t (engine/code/qcommon/q_shared.h), 272 bytes, full field coverage. */
typedef struct {
	int handle; /* cvarHandle_t */
	int modificationCount;
	float value;
	int integer;
	char string[256];
} qvm_vmCvar_t;
_Static_assert(sizeof(qvm_vmCvar_t) == 272, "qvm_vmCvar_t size");
_Static_assert(_Alignof(qvm_vmCvar_t) == 4, "qvm_vmCvar_t alignment");
_Static_assert(offsetof(qvm_vmCvar_t, handle) == 0, "qvm_vmCvar_t.handle offset");
_Static_assert(offsetof(qvm_vmCvar_t, modificationCount) == 4, "qvm_vmCvar_t.modificationCount offset");
_Static_assert(offsetof(qvm_vmCvar_t, value) == 8, "qvm_vmCvar_t.value offset");
_Static_assert(offsetof(qvm_vmCvar_t, integer) == 12, "qvm_vmCvar_t.integer offset");
_Static_assert(offsetof(qvm_vmCvar_t, string) == 16, "qvm_vmCvar_t.string offset");

/* gameState_t (engine/code/qcommon/q_shared.h), 20100 bytes, full field coverage. */
typedef struct {
	int stringOffsets[1024];
	char stringData[16000];
	int dataCount;
} qvm_gameState_t;
_Static_assert(sizeof(qvm_gameState_t) == 20100, "qvm_gameState_t size");
_Static_assert(_Alignof(qvm_gameState_t) == 4, "qvm_gameState_t alignment");
_Static_assert(offsetof(qvm_gameState_t, stringOffsets) == 0, "qvm_gameState_t.stringOffsets offset");
_Static_assert(offsetof(qvm_gameState_t, stringData) == 4096, "qvm_gameState_t.stringData offset");
_Static_assert(offsetof(qvm_gameState_t, dataCount) == 20096, "qvm_gameState_t.dataCount offset");

/* pc_token_t (engine/code/qcommon/q_shared.h), 1040 bytes, full field coverage. */
typedef struct {
	int type;
	int subtype;
	int intvalue;
	float floatvalue;
	char string[1024];
} qvm_pc_token_t;
_Static_assert(sizeof(qvm_pc_token_t) == 1040, "qvm_pc_token_t size");
_Static_assert(_Alignof(qvm_pc_token_t) == 4, "qvm_pc_token_t alignment");
_Static_assert(offsetof(qvm_pc_token_t, type) == 0, "qvm_pc_token_t.type offset");
_Static_assert(offsetof(qvm_pc_token_t, subtype) == 4, "qvm_pc_token_t.subtype offset");
_Static_assert(offsetof(qvm_pc_token_t, intvalue) == 8, "qvm_pc_token_t.intvalue offset");
_Static_assert(offsetof(qvm_pc_token_t, floatvalue) == 12, "qvm_pc_token_t.floatvalue offset");
_Static_assert(offsetof(qvm_pc_token_t, string) == 16, "qvm_pc_token_t.string offset");

/* entityShared_t (engine/code/game/g_public.h), 308 bytes, full field coverage. */
typedef struct {
	qvm_entityState_t unused; /* entityState_t */
	int linked; /* qboolean */
	int linkcount;
	int svFlags;
	int singleClient;
	int bmodel; /* qboolean */
	qvm_vec3_t mins; /* vec3_t */
	qvm_vec3_t maxs; /* vec3_t */
	int contents;
	qvm_vec3_t absmin; /* vec3_t */
	qvm_vec3_t absmax; /* vec3_t */
	qvm_vec3_t currentOrigin; /* vec3_t */
	qvm_vec3_t currentAngles; /* vec3_t */
	int ownerNum;
} qvm_entityShared_t;
_Static_assert(sizeof(qvm_entityShared_t) == 308, "qvm_entityShared_t size");
_Static_assert(_Alignof(qvm_entityShared_t) == 4, "qvm_entityShared_t alignment");
_Static_assert(offsetof(qvm_entityShared_t, unused) == 0, "qvm_entityShared_t.unused offset");
_Static_assert(offsetof(qvm_entityShared_t, linked) == 208, "qvm_entityShared_t.linked offset");
_Static_assert(offsetof(qvm_entityShared_t, linkcount) == 212, "qvm_entityShared_t.linkcount offset");
_Static_assert(offsetof(qvm_entityShared_t, svFlags) == 216, "qvm_entityShared_t.svFlags offset");
_Static_assert(offsetof(qvm_entityShared_t, singleClient) == 220, "qvm_entityShared_t.singleClient offset");
_Static_assert(offsetof(qvm_entityShared_t, bmodel) == 224, "qvm_entityShared_t.bmodel offset");
_Static_assert(offsetof(qvm_entityShared_t, mins) == 228, "qvm_entityShared_t.mins offset");
_Static_assert(offsetof(qvm_entityShared_t, maxs) == 240, "qvm_entityShared_t.maxs offset");
_Static_assert(offsetof(qvm_entityShared_t, contents) == 252, "qvm_entityShared_t.contents offset");
_Static_assert(offsetof(qvm_entityShared_t, absmin) == 256, "qvm_entityShared_t.absmin offset");
_Static_assert(offsetof(qvm_entityShared_t, absmax) == 268, "qvm_entityShared_t.absmax offset");
_Static_assert(offsetof(qvm_entityShared_t, currentOrigin) == 280, "qvm_entityShared_t.currentOrigin offset");
_Static_assert(offsetof(qvm_entityShared_t, currentAngles) == 292, "qvm_entityShared_t.currentAngles offset");
_Static_assert(offsetof(qvm_entityShared_t, ownerNum) == 304, "qvm_entityShared_t.ownerNum offset");

/* sharedEntity_t (engine/code/game/g_public.h), 516 bytes, full field coverage. */
typedef struct {
	qvm_entityState_t s; /* entityState_t */
	qvm_entityShared_t r; /* entityShared_t */
} qvm_sharedEntity_t;
_Static_assert(sizeof(qvm_sharedEntity_t) == 516, "qvm_sharedEntity_t size");
_Static_assert(_Alignof(qvm_sharedEntity_t) == 4, "qvm_sharedEntity_t alignment");
_Static_assert(offsetof(qvm_sharedEntity_t, s) == 0, "qvm_sharedEntity_t.s offset");
_Static_assert(offsetof(qvm_sharedEntity_t, r) == 208, "qvm_sharedEntity_t.r offset");

/* snapshot_t (engine/code/cgame/cg_public.h), 53772 bytes, full field coverage. */
typedef struct {
	int snapFlags;
	int ping;
	int serverTime;
	unsigned char areamask[32]; /* byte */
	qvm_playerState_t ps; /* playerState_t */
	int numEntities;
	qvm_entityState_t entities[256]; /* entityState_t */
	int numServerCommands;
	int serverCommandSequence;
} qvm_snapshot_t;
_Static_assert(sizeof(qvm_snapshot_t) == 53772, "qvm_snapshot_t size");
_Static_assert(_Alignof(qvm_snapshot_t) == 4, "qvm_snapshot_t alignment");
_Static_assert(offsetof(qvm_snapshot_t, snapFlags) == 0, "qvm_snapshot_t.snapFlags offset");
_Static_assert(offsetof(qvm_snapshot_t, ping) == 4, "qvm_snapshot_t.ping offset");
_Static_assert(offsetof(qvm_snapshot_t, serverTime) == 8, "qvm_snapshot_t.serverTime offset");
_Static_assert(offsetof(qvm_snapshot_t, areamask) == 12, "qvm_snapshot_t.areamask offset");
_Static_assert(offsetof(qvm_snapshot_t, ps) == 44, "qvm_snapshot_t.ps offset");
_Static_assert(offsetof(qvm_snapshot_t, numEntities) == 512, "qvm_snapshot_t.numEntities offset");
_Static_assert(offsetof(qvm_snapshot_t, entities) == 516, "qvm_snapshot_t.entities offset");
_Static_assert(offsetof(qvm_snapshot_t, numServerCommands) == 53764, "qvm_snapshot_t.numServerCommands offset");
_Static_assert(offsetof(qvm_snapshot_t, serverCommandSequence) == 53768, "qvm_snapshot_t.serverCommandSequence offset");

/* glconfig_t (engine/code/renderercommon/tr_types.h), 11332 bytes, full field coverage. */
typedef struct {
	char renderer_string[1024];
	char vendor_string[1024];
	char version_string[1024];
	char extensions_string[8192];
	int maxTextureSize;
	int numTextureUnits;
	int colorBits;
	int depthBits;
	int stencilBits;
	int driverType; /* glDriverType_t */
	int hardwareType; /* glHardwareType_t */
	int deviceSupportsGamma; /* qboolean */
	int textureCompression; /* textureCompression_t */
	int textureEnvAddAvailable; /* qboolean */
	int vidWidth;
	int vidHeight;
	float windowAspect;
	int displayFrequency;
	int isFullscreen; /* qboolean */
	int stereoEnabled; /* qboolean */
	int smpActive; /* qboolean */
} qvm_glconfig_t;
_Static_assert(sizeof(qvm_glconfig_t) == 11332, "qvm_glconfig_t size");
_Static_assert(_Alignof(qvm_glconfig_t) == 4, "qvm_glconfig_t alignment");
_Static_assert(offsetof(qvm_glconfig_t, renderer_string) == 0, "qvm_glconfig_t.renderer_string offset");
_Static_assert(offsetof(qvm_glconfig_t, vendor_string) == 1024, "qvm_glconfig_t.vendor_string offset");
_Static_assert(offsetof(qvm_glconfig_t, version_string) == 2048, "qvm_glconfig_t.version_string offset");
_Static_assert(offsetof(qvm_glconfig_t, extensions_string) == 3072, "qvm_glconfig_t.extensions_string offset");
_Static_assert(offsetof(qvm_glconfig_t, maxTextureSize) == 11264, "qvm_glconfig_t.maxTextureSize offset");
_Static_assert(offsetof(qvm_glconfig_t, numTextureUnits) == 11268, "qvm_glconfig_t.numTextureUnits offset");
_Static_assert(offsetof(qvm_glconfig_t, colorBits) == 11272, "qvm_glconfig_t.colorBits offset");
_Static_assert(offsetof(qvm_glconfig_t, depthBits) == 11276, "qvm_glconfig_t.depthBits offset");
_Static_assert(offsetof(qvm_glconfig_t, stencilBits) == 11280, "qvm_glconfig_t.stencilBits offset");
_Static_assert(offsetof(qvm_glconfig_t, driverType) == 11284, "qvm_glconfig_t.driverType offset");
_Static_assert(offsetof(qvm_glconfig_t, hardwareType) == 11288, "qvm_glconfig_t.hardwareType offset");
_Static_assert(offsetof(qvm_glconfig_t, deviceSupportsGamma) == 11292, "qvm_glconfig_t.deviceSupportsGamma offset");
_Static_assert(offsetof(qvm_glconfig_t, textureCompression) == 11296, "qvm_glconfig_t.textureCompression offset");
_Static_assert(offsetof(qvm_glconfig_t, textureEnvAddAvailable) == 11300, "qvm_glconfig_t.textureEnvAddAvailable offset");
_Static_assert(offsetof(qvm_glconfig_t, vidWidth) == 11304, "qvm_glconfig_t.vidWidth offset");
_Static_assert(offsetof(qvm_glconfig_t, vidHeight) == 11308, "qvm_glconfig_t.vidHeight offset");
_Static_assert(offsetof(qvm_glconfig_t, windowAspect) == 11312, "qvm_glconfig_t.windowAspect offset");
_Static_assert(offsetof(qvm_glconfig_t, displayFrequency) == 11316, "qvm_glconfig_t.displayFrequency offset");
_Static_assert(offsetof(qvm_glconfig_t, isFullscreen) == 11320, "qvm_glconfig_t.isFullscreen offset");
_Static_assert(offsetof(qvm_glconfig_t, stereoEnabled) == 11324, "qvm_glconfig_t.stereoEnabled offset");
_Static_assert(offsetof(qvm_glconfig_t, smpActive) == 11328, "qvm_glconfig_t.smpActive offset");

/* refEntity_t (engine/code/renderercommon/tr_types.h), 140 bytes, full field coverage. */
typedef struct {
	int reType; /* refEntityType_t */
	int renderfx;
	int hModel; /* qhandle_t */
	qvm_vec3_t lightingOrigin; /* vec3_t */
	float shadowPlane;
	qvm_vec3_t axis[3]; /* vec3_t */
	int nonNormalizedAxes; /* qboolean */
	float origin[3];
	int frame;
	float oldorigin[3];
	int oldframe;
	float backlerp;
	int skinNum;
	int customSkin; /* qhandle_t */
	int customShader; /* qhandle_t */
	unsigned char shaderRGBA[4]; /* byte */
	float shaderTexCoord[2];
	float shaderTime;
	float radius;
	float rotation;
} qvm_refEntity_t;
_Static_assert(sizeof(qvm_refEntity_t) == 140, "qvm_refEntity_t size");
_Static_assert(_Alignof(qvm_refEntity_t) == 4, "qvm_refEntity_t alignment");
_Static_assert(offsetof(qvm_refEntity_t, reType) == 0, "qvm_refEntity_t.reType offset");
_Static_assert(offsetof(qvm_refEntity_t, renderfx) == 4, "qvm_refEntity_t.renderfx offset");
_Static_assert(offsetof(qvm_refEntity_t, hModel) == 8, "qvm_refEntity_t.hModel offset");
_Static_assert(offsetof(qvm_refEntity_t, lightingOrigin) == 12, "qvm_refEntity_t.lightingOrigin offset");
_Static_assert(offsetof(qvm_refEntity_t, shadowPlane) == 24, "qvm_refEntity_t.shadowPlane offset");
_Static_assert(offsetof(qvm_refEntity_t, axis) == 28, "qvm_refEntity_t.axis offset");
_Static_assert(offsetof(qvm_refEntity_t, nonNormalizedAxes) == 64, "qvm_refEntity_t.nonNormalizedAxes offset");
_Static_assert(offsetof(qvm_refEntity_t, origin) == 68, "qvm_refEntity_t.origin offset");
_Static_assert(offsetof(qvm_refEntity_t, frame) == 80, "qvm_refEntity_t.frame offset");
_Static_assert(offsetof(qvm_refEntity_t, oldorigin) == 84, "qvm_refEntity_t.oldorigin offset");
_Static_assert(offsetof(qvm_refEntity_t, oldframe) == 96, "qvm_refEntity_t.oldframe offset");
_Static_assert(offsetof(qvm_refEntity_t, backlerp) == 100, "qvm_refEntity_t.backlerp offset");
_Static_assert(offsetof(qvm_refEntity_t, skinNum) == 104, "qvm_refEntity_t.skinNum offset");
_Static_assert(offsetof(qvm_refEntity_t, customSkin) == 108, "qvm_refEntity_t.customSkin offset");
_Static_assert(offsetof(qvm_refEntity_t, customShader) == 112, "qvm_refEntity_t.customShader offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderRGBA) == 116, "qvm_refEntity_t.shaderRGBA offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderTexCoord) == 120, "qvm_refEntity_t.shaderTexCoord offset");
_Static_assert(offsetof(qvm_refEntity_t, shaderTime) == 128, "qvm_refEntity_t.shaderTime offset");
_Static_assert(offsetof(qvm_refEntity_t, radius) == 132, "qvm_refEntity_t.radius offset");
_Static_assert(offsetof(qvm_refEntity_t, rotation) == 136, "qvm_refEntity_t.rotation offset");

/* refdef_t (engine/code/renderercommon/tr_types.h), 368 bytes, full field coverage. */
typedef struct {
	int x;
	int y;
	int width;
	int height;
	float fov_x;
	float fov_y;
	qvm_vec3_t vieworg; /* vec3_t */
	qvm_vec3_t viewaxis[3]; /* vec3_t */
	int time;
	int rdflags;
	unsigned char areamask[32]; /* byte */
	char text[8][32];
} qvm_refdef_t;
_Static_assert(sizeof(qvm_refdef_t) == 368, "qvm_refdef_t size");
_Static_assert(_Alignof(qvm_refdef_t) == 4, "qvm_refdef_t alignment");
_Static_assert(offsetof(qvm_refdef_t, x) == 0, "qvm_refdef_t.x offset");
_Static_assert(offsetof(qvm_refdef_t, y) == 4, "qvm_refdef_t.y offset");
_Static_assert(offsetof(qvm_refdef_t, width) == 8, "qvm_refdef_t.width offset");
_Static_assert(offsetof(qvm_refdef_t, height) == 12, "qvm_refdef_t.height offset");
_Static_assert(offsetof(qvm_refdef_t, fov_x) == 16, "qvm_refdef_t.fov_x offset");
_Static_assert(offsetof(qvm_refdef_t, fov_y) == 20, "qvm_refdef_t.fov_y offset");
_Static_assert(offsetof(qvm_refdef_t, vieworg) == 24, "qvm_refdef_t.vieworg offset");
_Static_assert(offsetof(qvm_refdef_t, viewaxis) == 36, "qvm_refdef_t.viewaxis offset");
_Static_assert(offsetof(qvm_refdef_t, time) == 72, "qvm_refdef_t.time offset");
_Static_assert(offsetof(qvm_refdef_t, rdflags) == 76, "qvm_refdef_t.rdflags offset");
_Static_assert(offsetof(qvm_refdef_t, areamask) == 80, "qvm_refdef_t.areamask offset");
_Static_assert(offsetof(qvm_refdef_t, text) == 112, "qvm_refdef_t.text offset");

#endif /* VM_SHARED_TYPES_H */
