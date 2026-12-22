// Runs the real FillCloudBox of tr_sky.c (with FillCloudySkySide and
// MakeSkyVec; extracted by check.py into clouds_c.inc) on seeded sky
// reaches, eyes, far planes, batch fill levels and layer sequences, and
// prints, as bit patterns, each input and what went into the batch.
#include "stand_in.h"

backEndState_t backEnd;
shaderCommands_t tess;
static jmp_buf dropped;
static void fail( int level, const char *fmt, ... ) { longjmp( dropped, 1 ); }
struct ri_s ri = { fail, lrintf };
#define SKY_SUBDIVISIONS 8
#define HALF_SKY_SUBDIVISIONS ( SKY_SUBDIVISIONS / 2 )
static float s_cloudTexCoords[6][SKY_SUBDIVISIONS+1][SKY_SUBDIVISIONS+1][2];
static float sky_mins[2][6], sky_maxs[2][6];
static float sky_min, sky_max;
static vec3_t s_skyPoints[SKY_SUBDIVISIONS+1][SKY_SUBDIVISIONS+1];
static float s_skyTexCoords[SKY_SUBDIVISIONS+1][SKY_SUBDIVISIONS+1][2];

#include "clouds_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float unit( void ) { return ( next32() % 2000001 ) * 0.000001f - 1.0f; }
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static void reach( void ) {
	int i;
	for ( i = 0; i < 24; i++ ) printf( " %08x", bits( i < 12 ? sky_mins[i / 6][i % 6] : sky_maxs[( i - 12 ) / 6][i % 6] ) );
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 500;
	int q, i, j, k, stage;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	printf( "c" );
	for ( i = 0; i < 6 * 9 * 9 * 2; i++ ) {
		float v = unit() * 3.2f;
		( &s_cloudTexCoords[0][0][0][0] )[i] = v;
		printf( " %08x", bits( v ) );
	}
	printf( "\n" );
	for ( q = 0; q < queries; q++ ) {
		int stages = 1 + next32() % 3;
		for ( i = 0; i < 6; i++ ) {
			int kind = next32() % 6;
			for ( j = 0; j < 2; j++ ) {
				float a, b;
				if ( kind == 0 ) { a = 9999; b = -9999; }
				else if ( kind == 1 ) { a = b = unit(); }
				else if ( kind == 2 ) { a = ( (int)( next32() % 9 ) - 4 ) / 4.0f; b = a + ( next32() % 3 ) / 4.0f; }
				else { a = unit() * ( kind == 5 ? 3 : 1 ); b = unit() * ( kind == 5 ? 3 : 1 ); if ( a > b ) { float c = a; a = b; b = c; } }
				sky_mins[j][i] = a;
				sky_maxs[j][i] = b;
			}
		}
		for ( k = 0; k < 3; k++ ) backEnd.viewParms.or.origin[k] = unit() * 4096;
		k = next32() % 4;
		backEnd.viewParms.zFar = k == 0 ? 1024 : ( next32() % 8000000 ) * 0.001f;
		tess.numVertexes = next32() % 10 < 7 ? next32() % 200 : 600 + next32() % 400;
		tess.numIndexes = next32() % 3000;
		if ( next32() % 8 == 0 ) {
			// aim at the batch limit: one layer's vertices exactly fill it, or leave one free
			float mins[2][6], maxs[2][6];
			int n0 = tess.numIndexes, edge = next32() % 2;
			memcpy( mins, sky_mins, sizeof( mins ) );
			memcpy( maxs, sky_maxs, sizeof( maxs ) );
			tess.numVertexes = 0;
			FillCloudBox( NULL, 1 );
			tess.numVertexes = SHADER_MAX_VERTEXES - tess.numVertexes - edge;
			if ( tess.numVertexes < 0 ) tess.numVertexes = 0;
			tess.numIndexes = n0;
			memcpy( sky_mins, mins, sizeof( mins ) );
			memcpy( sky_maxs, maxs, sizeof( maxs ) );
		}
		for ( stage = next32() % 2 ? 0 : 1; stage < stages + 1; stage++ ) {
			int v0 = tess.numVertexes, n0 = tess.numIndexes;
			printf( "q %d %d %d %08x %08x %08x %08x", stage, v0, n0, bits( backEnd.viewParms.or.origin[0] ),
				bits( backEnd.viewParms.or.origin[1] ), bits( backEnd.viewParms.or.origin[2] ), bits( backEnd.viewParms.zFar ) );
			reach();
			printf( " =" );
			if ( setjmp( dropped ) ) {
				printf( " error\n" );
				break;
			}
			FillCloudBox( NULL, stage );
			printf( " %d %d", tess.numVertexes - v0, tess.numIndexes - n0 );
			reach();
			for ( i = v0; i < tess.numVertexes; i++ )
				printf( " %08x %08x %08x %08x %08x", bits( tess.xyz[i][0] ), bits( tess.xyz[i][1] ), bits( tess.xyz[i][2] ),
					bits( tess.texCoords[i][0] ), bits( tess.texCoords[i][1] ) );
			for ( i = n0; i < tess.numIndexes; i++ ) printf( " %d", tess.indexes[i] );
			printf( "\n" );
		}
	}
	printf( "done\n" );
	return 0;
}
