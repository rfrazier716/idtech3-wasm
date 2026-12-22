// Runs the real R_InitSkyTexCoords of tr_sky.c (with MakeSkyVec; extracted by
// check.py into sky_c.inc) on seeded cloud heights and prints, as bit
// patterns, the height and the 972 cloud coordinates it works out.
#include "stand_in.h"

backEndState_t backEnd;
static void fail( int level, const char *fmt, ... ) { printf( "error\n" ); exit( 2 ); }
struct ri_s ri = { fail };
static float sky_min, sky_max;
#define SQRT3 1
#define SKY_SUBDIVISIONS 8
#define HALF_SKY_SUBDIVISIONS 4
static float s_cloudTexCoords[6][SKY_SUBDIVISIONS+1][SKY_SUBDIVISIONS+1][2];
static float s_cloudTexP[6][SKY_SUBDIVISIONS+1][SKY_SUBDIVISIONS+1];

// as q_math.c
float Q_acos(float c) {
	float angle = acos(c);
	if (angle > M_PI) return (float)M_PI;
	if (angle < -M_PI) return (float)M_PI;
	return angle;
}
vec_t VectorNormalize( vec3_t v ) {
	float length, ilength;
	length = v[0]*v[0] + v[1]*v[1] + v[2]*v[2];
	if ( length ) {
		ilength = 1/(float)sqrt (length);
		length *= ilength;
		v[0] *= ilength; v[1] *= ilength; v[2] *= ilength;
	}
	return length;
}

#include "sky_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20;
	int q, i, t, s;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	sky_min = 1.0 / 256.0f;
	sky_max = 255.0 / 256.0f;
	for ( q = 0; q < queries; q++ ) {
		int k = next32() % 6;
		float h = k == 0 ? 128 : k == 1 ? 0 : k == 2 ? 512 : ( next32() % 4000001 ) * 0.001f;
		R_InitSkyTexCoords( h );
		printf( "q %08x =", bits( h ) );
		for ( i = 0; i < 6; i++ )
			for ( t = 0; t <= SKY_SUBDIVISIONS; t++ )
				for ( s = 0; s <= SKY_SUBDIVISIONS; s++ )
					printf( " %08x %08x", bits( s_cloudTexCoords[i][t][s][0] ), bits( s_cloudTexCoords[i][t][s][1] ) );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
