// Runs the real sky box clipping of tr_sky.c (extracted by check.py into
// sky_c.inc) on seeded triangle soups and viewers, and prints, as bit
// patterns, each input and the rectangles it finds.
#include "stand_in.h"

backEndState_t backEnd;
static void fail( int level, const char *fmt, ... ) { printf( "error\n" ); exit( 2 ); }
struct ri_s ri = { fail };

#include "sky_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.000001f * scale;
	if ( ( k & 31 ) == 0 ) v = 0;
	if ( ( k & 31 ) == 1 ) v = -0.0f;
	if ( ( k & 31 ) == 2 ) v = 0.1f * scale;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 2000;
	static shaderCommands_t tess;
	int q, i, j;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( q = 0; q < queries; q++ ) {
		int verts = 3 + next32() % 30;
		int tris = 1 + next32() % 12;
		float scale = ( next32() & 1 ) ? 1 : 4000;
		for ( j = 0; j < 3; j++ ) backEnd.viewParms.or.origin[j] = pick( 500 );
		for ( i = 0; i < verts; i++ ) {
			for ( j = 0; j < 3; j++ ) tess.xyz[i][j] = pick( scale ) + ( ( next32() & 3 ) ? 0 : backEnd.viewParms.or.origin[j] );
			tess.xyz[i][3] = 1;
		}
		tess.numIndexes = tris * 3;
		for ( i = 0; i < tess.numIndexes; i++ ) tess.indexes[i] = next32() % verts;
		printf( "q %d %d", verts, tess.numIndexes );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.origin[j] ) );
		for ( i = 0; i < verts; i++ )
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( tess.xyz[i][j] ) );
		for ( i = 0; i < tess.numIndexes; i++ ) printf( " %x", tess.indexes[i] );
		RB_ClipSkyPolygons( &tess );
		printf( " =" );
		for ( i = 0; i < 6; i++ ) printf( " %08x %08x %08x %08x", bits( sky_mins[0][i] ), bits( sky_mins[1][i] ), bits( sky_maxs[0][i] ), bits( sky_maxs[1][i] ) );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
