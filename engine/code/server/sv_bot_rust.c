/*
 * sv_bot_rust.c -- debug polygon storage and botlib file
 * bytes for the Rust botlib instance.
 *
 * C botlib deleted from the product build 2026-12-26
 * (Ryan verdict; source retained in engine/code/botlib
 * as reference, C-only golden buildable from history).
 * The trap adapter that called botlib_export is gone:
 * dispatch is all-Rust, PC traps settle on rust/script.
 * What remains is the debug polygon table the game
 * trap and BotDrawDebugPolygons share, and the VFS
 * file read the Rust instance loads botfiles through.
 */

#include "server.h"

typedef struct bot_debugpoly_s {
	int inuse;
	int color;
	int numPoints;
	vec3_t points[128];
} bot_debugpoly_t;

static bot_debugpoly_t *debugpolygons;
static int bot_maxdebugpolys;

void idt3_c_bot_init( void ) {
	if ( debugpolygons ) {
		Z_Free( debugpolygons );
	}
	bot_maxdebugpolys = Cvar_VariableIntegerValue( "bot_maxdebugpolys" );
	debugpolygons = Z_Malloc( sizeof( bot_debugpoly_t ) * bot_maxdebugpolys );
}

int idt3_c_bot_debug_polygon_create( int color, int numPoints, vec3_t *points ) {
	bot_debugpoly_t *poly;
	int i;

	if ( !debugpolygons ) {
		return 0;
	}
	for ( i = 1; i < bot_maxdebugpolys; i++ ) {
		if ( !debugpolygons[i].inuse ) {
			break;
		}
	}
	if ( i >= bot_maxdebugpolys ) {
		return 0;
	}
	poly = &debugpolygons[i];
	poly->inuse = qtrue;
	poly->color = color;
	poly->numPoints = numPoints;
	Com_Memcpy( poly->points, points, numPoints * sizeof( vec3_t ) );
	return i;
}

void idt3_c_bot_debug_polygon_delete( int id ) {
	if ( !debugpolygons ) {
		return;
	}
	debugpolygons[id].inuse = qfalse;
}

void BotDrawDebugPolygons( void (*drawPoly)( int color, int numPoints,
	float *points ), int value ) {
	int i;

	(void)value;
	if ( !debugpolygons ) {
		return;
	}
	for ( i = 0; i < bot_maxdebugpolys; i++ ) {
		bot_debugpoly_t *poly = &debugpolygons[i];

		if ( !poly->inuse ) {
			continue;
		}
		drawPoly( poly->color, poly->numPoints,
			(float *)poly->points );
	}
}

#ifdef IDT3_RUST_BOTLIB
/*
 * File bytes for the Rust botlib instance (binder feature
 * "rust-botlib"), the pc_rust.c shape: the instance reads
 * botfiles and the .aas through the VFS, and the empty-name
 * FS_ReadFile fatal must not longjmp across Rust frames.
 */
int idt3_c_botlib_read_file( const char *path, void **out_buf ) {
	if ( !path || !path[0] ) {
		if ( out_buf ) {
			*out_buf = NULL;
		}
		return -1;
	}
	return FS_ReadFile( path, out_buf );
}

void idt3_c_botlib_free_file( void *buf ) {
	FS_FreeFile( buf );
}
#endif
