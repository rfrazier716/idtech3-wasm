/*
 * template_game.c -- the C twin of guest/template: a minimal game
 * module written against the generated header package instead of
 * the engine headers.
 *
 * The generated prototypes (game_trap_prototypes.h) assume the
 * module-local types are already declared. The generated shared
 * types (shared_types.h) carry a qvm_ prefix so they can sit beside
 * the real headers; here we alias the ones this module uses to
 * their plain names and stub the rest as opaque. That is the whole
 * drop-in recipe for a C author who does not want to vendor the
 * engine header tree: alias, include, write vmMain.
 *
 * Build (from the repo root, q3tools built by any guest build):
 *   q3lcc -DQAGAME -o template_game.asm examples/c-guest/template_game.c
 *   q3asm -o qagame.qvm template_game.asm \
 *       harness/checks/qvm-traps/generated/game_syscalls.asm
 * guest/check/check.py does exactly this and drives the result.
 */

#include "../../harness/checks/qvm-traps/generated/shared_types.h"

/* Plain names for the generated shared types this package uses. */
typedef qvm_vec3_t vec3_t;
typedef qvm_usercmd_t usercmd_t;
typedef qvm_trace_t trace_t;
typedef qvm_playerState_t playerState_t;
typedef qvm_vmCvar_t vmCvar_t;

/* Types the prototype header names but this module never touches.
 * Handles and enums are ints at the trap boundary; struct types are
 * opaque because only pointers to them cross. A module that uses
 * one replaces the stub with the real layout from shared_types.h
 * (qvm_ alias) or its own gentity_t-style published prefix. */
typedef int qboolean;
typedef int fileHandle_t;
typedef int fsMode_t;
typedef int qhandle_t;
typedef int sfxHandle_t;
typedef int clipHandle_t;
typedef struct gentity_s gentity_t;
typedef struct pc_token_s pc_token_t;
typedef struct qtime_s qtime_t;

#include "../../harness/checks/qvm-traps/generated/game_trap_prototypes.h"

/* gameExport_t (g_public.h) */
#define GAME_INIT 0
#define GAME_SHUTDOWN 1
#define GAME_RUN_FRAME 8

static int levelTime;
static int frames;

int vmMain(int command, int arg0, int arg1, int arg2) {
	switch (command) {
	case GAME_INIT:
		levelTime = arg0;
		frames = 0;
		trap_Print("c template: game initialized\n");
		return 0;
	case GAME_SHUTDOWN:
		trap_Print("c template: shutdown\n");
		return 0;
	case GAME_RUN_FRAME:
		levelTime = arg0;
		frames++;
		return frames;
	default:
		return -1;
	}
}
