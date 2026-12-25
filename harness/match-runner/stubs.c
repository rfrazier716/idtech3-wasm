/*
 * stubs.c -- engine services for the headless match runner.
 *
 * Real botlib and the adapter (sv_bot_rust.c) link against
 * the engine's Com_/FS_/Z_/Hunk_/Cvar_ surface. The product
 * provides it from qcommon; this test binary provides the
 * smallest honest version: FS over one extracted pack
 * directory (IDT3_MATCH_FS_ROOT, set by the runner
 * to the extracted pack; default ./bot-fs), zone and
 * hunk over malloc/calloc, cvars answered from a tiny table
 * the Rust side can extend through idt3_match_set_cvar.
 * Com_Error prints and aborts: a raise here is a runner
 * failure, never a pass.
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <sys/stat.h>

#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"
#include "botlib/botlib.h"

/* Adapter globals sv_bot.c owns in the product. */
botlib_export_t *botlib_export;
int bot_enable = 1;

static cvar_t basegame_cvar = { "com_basegame", "baseoa" };
cvar_t *com_basegame = &basegame_cvar;

/* Botlib's random stream, seeded per match by the runner
 * through idt3_match_set_rand_seed. The LCG and the seed
 * xor match the harness ledger stream (sv_harness.c
 * BotLib_Rand), so a native match and a Wasm harness match
 * at the same seed draw the same botlib randoms. */
static unsigned int bot_rand_state = 1337u ^ 0x626f7473u;

void idt3_match_set_rand_seed( int seed ) {
	bot_rand_state = (unsigned int)seed ^ 0x626f7473u; /* "bots" */
}

int BotLib_Rand( void ) {
	bot_rand_state = bot_rand_state * 1664525u + 1013904223u;
	return (int)( ( bot_rand_state >> 16 ) & 0x7fff );
}

void QDECL Com_Printf( const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	vfprintf( stderr, fmt, ap );
	va_end( ap );
}

void QDECL Com_Error( int code, const char *fmt, ... ) {
	va_list ap;
	fprintf( stderr, "Com_Error(%d): ", code );
	va_start( ap, fmt );
	vfprintf( stderr, fmt, ap );
	va_end( ap );
	fprintf( stderr, "\n" );
	abort();
}

qboolean Sys_VClockActive( void ) { return qfalse; }
int Sys_VClockMs( void ) { return 0; }

/* ---- zone / hunk over malloc ---- */

void *Z_MallocDebug( int size, char *label, char *file, int line ) {
	void *p = calloc( 1, size > 0 ? size : 1 );
	if ( !p ) Com_Error( ERR_FATAL, "Z_Malloc %d", size );
	(void)label; (void)file; (void)line;
	return p;
}

void *Z_TagMallocDebug( int size, int tag, char *label, char *file, int line ) {
	void *p = malloc( size > 0 ? size : 1 );
	if ( !p ) Com_Error( ERR_FATAL, "Z_TagMalloc %d", size );
	(void)tag; (void)label; (void)file; (void)line;
	return p;
}

void Z_Free( void *ptr ) { free( ptr ); }
int Z_AvailableMemory( void ) { return 1 << 28; }

void *Hunk_AllocDebug( int size, ha_pref preference, char *label, char *file, int line ) {
	(void)preference; (void)label; (void)file; (void)line;
	return Z_MallocDebug( size, label, file, line );
}

qboolean Hunk_CheckMark( void ) { return qfalse; }

/* ---- cvars: a tiny table ---- */

#define MAX_STUB_CVARS 64
static struct { char name[64]; char value[128]; } stub_cvars[MAX_STUB_CVARS];
static int stub_cvar_count;

void idt3_match_set_cvar( const char *name, const char *value ) {
	int i;
	for ( i = 0; i < stub_cvar_count; i++ ) {
		if ( !strcmp( stub_cvars[i].name, name ) ) {
			strncpy( stub_cvars[i].value, value, sizeof( stub_cvars[i].value ) - 1 );
			return;
		}
	}
	if ( stub_cvar_count < MAX_STUB_CVARS ) {
		strncpy( stub_cvars[stub_cvar_count].name, name, 63 );
		strncpy( stub_cvars[stub_cvar_count].value, value, 127 );
		stub_cvar_count++;
	}
}

char *Cvar_VariableString( const char *var_name ) {
	int i;
	for ( i = 0; i < stub_cvar_count; i++ ) {
		if ( !strcmp( stub_cvars[i].name, var_name ) ) {
			return stub_cvars[i].value;
		}
	}
	return "";
}

int Cvar_VariableIntegerValue( const char *var_name ) {
	return atoi( Cvar_VariableString( var_name ) );
}

/* ---- FS over one directory ---- */

#define MAX_STUB_FILES 64
static FILE *stub_files[MAX_STUB_FILES];

static const char *FsRoot( void ) {
	const char *root = getenv( "IDT3_MATCH_FS_ROOT" );
	return root ? root : "bot-fs";
}

char *FS_BuildOSPath( const char *base, const char *game, const char *qpath ) {
	static char path[1024];
	if ( game && game[0] ) {
		snprintf( path, sizeof( path ), "%s/%s/%s", base, game, qpath );
	} else {
		snprintf( path, sizeof( path ), "%s/%s", base, qpath );
	}
	return path;
}

int FS_FOpenFileByMode( const char *qpath, fileHandle_t *f, fsMode_t mode ) {
	char path[1024];
	FILE *file;
	int i;
	struct stat st;

	*f = 0;
	snprintf( path, sizeof( path ), "%s/%s", FsRoot(), qpath );
	file = fopen( path, mode == FS_READ ? "rb" : mode == FS_APPEND ? "ab" : "wb" );
	if ( !file ) {
		return -1;
	}
	for ( i = 1; i < MAX_STUB_FILES; i++ ) {
		if ( !stub_files[i] ) {
			stub_files[i] = file;
			*f = i;
			if ( stat( path, &st ) == 0 ) {
				return (int)st.st_size;
			}
			return 0;
		}
	}
	fclose( file );
	return -1;
}

int FS_Read( void *buffer, int len, fileHandle_t f ) {
	if ( f <= 0 || f >= MAX_STUB_FILES || !stub_files[f] ) return 0;
	return (int)fread( buffer, 1, len, stub_files[f] );
}

int FS_Write( const void *buffer, int len, fileHandle_t f ) {
	if ( f <= 0 || f >= MAX_STUB_FILES || !stub_files[f] ) return 0;
	return (int)fwrite( buffer, 1, len, stub_files[f] );
}

void FS_FCloseFile( fileHandle_t f ) {
	if ( f > 0 && f < MAX_STUB_FILES && stub_files[f] ) {
		fclose( stub_files[f] );
		stub_files[f] = NULL;
	}
}

int FS_Seek( fileHandle_t f, long offset, int origin ) {
	int whence = origin == FS_SEEK_CUR ? SEEK_CUR
		: origin == FS_SEEK_END ? SEEK_END : SEEK_SET;
	if ( f <= 0 || f >= MAX_STUB_FILES || !stub_files[f] ) return -1;
	return fseek( stub_files[f], offset, whence );
}
