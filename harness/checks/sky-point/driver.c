// Runs the real MakeSkyVec of tr_sky.c (extracted by check.py into sky_c.inc)
// on seeded sides, grid positions, far planes and seam edges, and prints, as
// bit patterns, each input and the point and picture coordinate it finds.
#include "stand_in.h"

backEndState_t backEnd;
static void fail( int level, const char *fmt, ... ) { printf( "error\n" ); exit( 2 ); }
struct ri_s ri = { fail };
static float sky_min, sky_max;
#define SQRT3 1

#include "sky_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 2000;
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( q = 0; q < queries; q++ ) {
		int side = next32() % 6;
		int k = next32() % 8;
		float s, t, st[2];
		vec3_t xyz;
		int withSt = next32() % 4 != 0;
		if ( next32() & 1 ) {
			s = ( (int)( next32() % 17 ) - 8 ) / 8.0f;
			t = ( (int)( next32() % 17 ) - 8 ) / 8.0f;
		} else {
			s = ( (int)( next32() % 6000001 ) - 3000000 ) * 0.000001f;
			t = ( (int)( next32() % 6000001 ) - 3000000 ) * 0.000001f;
		}
		backEnd.viewParms.zFar = k == 0 ? 1024 : k == 1 ? 0 : ( next32() % 8000000 ) * 0.001f;
		if ( next32() & 1 ) { sky_min = 0; sky_max = 1; } else { sky_min = 1.0 / 256.0f; sky_max = 255.0 / 256.0f; }
		MakeSkyVec( s, t, side, withSt ? st : NULL, xyz );
		printf( "q %d %d %08x %08x %08x %08x %08x =", side, withSt, bits( s ), bits( t ),
			bits( backEnd.viewParms.zFar ), bits( sky_min ), bits( sky_max ) );
		printf( " %08x %08x %08x", bits( xyz[0] ), bits( xyz[1] ), bits( xyz[2] ) );
		if ( withSt ) printf( " %08x %08x", bits( st[0] ), bits( st[1] ) );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
