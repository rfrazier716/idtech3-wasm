/* View-PVS check, C arm: asks CM_InViewPVS (reference.c, the C rule of
 * tr_world.c R_inPVS on the cm_*.c tree) about many pairs of points on
 * each map and prints every eye's 384 answers packed as bits, byte k
 * holding answers 8k to 8k+7. The Rust arm is drive.rs, calling
 * rust/collision natively (E5 re-root) with the same case generation;
 * check.py compares the lines. Points on a 64-unit lattice lie on the
 * axial splits of the map, where the renderer's rule (ties go to the
 * back) differs from CM_PointLeafnum.
 *
 * usage: driver FAULT SECTION MAP... (fault is for the Rust arm) */
#include "host.h"

static uint32_t rng_state;

static uint32_t rng_u32( void ) {
	uint32_t x = rng_state;
	x ^= x << 13;
	x ^= x >> 17;
	x ^= x << 5;
	return rng_state = x;
}

static float rng_range( float lo, float hi ) {
	return lo + (float)( rng_u32() & 0xFFFFu ) / 65535.0f * ( hi - lo );
}

#define POINTS 384

static void make_points( vec3_t *pts, const vec3_t mins, const vec3_t maxs ) {
	int i, k;
	for ( i = 0; i < POINTS; i++ ) {
		for ( k = 0; k < 3; k++ ) {
			float v = rng_range( mins[k] - 32.0f, maxs[k] + 32.0f );
			switch ( i % 4 ) {
			case 0: v = 64.0f * floorf( v / 64.0f ); break; /* on axial splits */
			case 1: v = 8.0f * floorf( v / 8.0f ); break;
			case 2: v = floorf( v ) + 0.5f; break;
			default: break;                                 /* anywhere */
			}
			pts[i][k] = v;
		}
	}
	/* outside the map on every side */
	VectorSet( pts[0], mins[0] - 4096.0f, mins[1] - 4096.0f, mins[2] - 4096.0f );
	VectorSet( pts[1], maxs[0] + 4096.0f, maxs[1] + 4096.0f, maxs[2] + 4096.0f );
	/* exactly on the world bounds */
	VectorCopy( mins, pts[2] );
	VectorCopy( maxs, pts[3] );
}

static void ask_unloaded( const char *tag ) {
	vec3_t a = { 0, 0, 0 };
	if ( setjmp( hostError ) ) {
		printf( "errors %s %s\n", tag, hostErrorText );
		return;
	}
	printf( "errors %s answer=%d\n", tag, (int)CM_InViewPVS( a, a ) );
}

static void exercise_map( const char *path, const char *label ) {
	static vec3_t pts[POINTS];
	vec3_t mins, maxs;
	int checksum = 0, i, j, seen = 0, self_seen = 0;

	Host_ResetHunk();
	if ( setjmp( hostError ) ) {
		printf( "world %s load_error %s\n", label, hostErrorText );
		return;
	}
	CM_LoadMap( path, qtrue, &checksum );
	CM_ModelBounds( CM_InlineModel( 0 ), mins, maxs );
	printf( "world %s meta clusters=%d\n", label, CM_NumClusters() );
	rng_state = 0x51CA7u ^ (uint32_t)checksum;
	make_points( pts, mins, maxs );
	for ( i = 0; i < POINTS; i++ ) {
		unsigned char bits[POINTS / 8];
		int row = 0, k;
		memset( bits, 0, sizeof( bits ) );
		for ( j = 0; j < POINTS; j++ ) {
			int s = CM_InViewPVS( pts[i], pts[j] ) ? 1 : 0;
			if ( s ) bits[j >> 3] |= 1 << ( j & 7 );
			row += s;
		}
		seen += row;
		self_seen += CM_InViewPVS( pts[i], pts[i] ) ? 1 : 0;
		printf( "world %s eye%d (%.2f %.2f %.2f) sees=%d bits=", label, i,
			pts[i][0], pts[i][1], pts[i][2], row );
		for ( k = 0; k < POINTS / 8; k++ ) printf( "%02x", bits[k] );
		printf( "\n" );
	}
	printf( "world %s total pairs=%d seen=%d self=%d\n", label, POINTS * POINTS, seen, self_seen );
	CM_ClearMap();
	ask_unloaded( "after_clear" );
}

int main( int argc, char **argv ) {
	const char *section;
	int i;

	if ( argc < 3 ) {
		fprintf( stderr, "usage: driver FAULT SECTION MAP...\n" );
		return 2;
	}
	hostFault = atoi( argv[1] );
	section = argv[2];
	Host_Init();
	Host_SetMapRoot( "" );
	if ( !strcmp( section, "all" ) || !strcmp( section, "errors" ) ) {
		ask_unloaded( "before_load" );
	}
	if ( !strcmp( section, "all" ) || !strcmp( section, "world" ) ) {
		for ( i = 3; i < argc; i++ ) {
			const char *base = strrchr( argv[i], '/' );
			exercise_map( argv[i], base ? base + 1 : argv[i] );
		}
	}
	return 0;
}
