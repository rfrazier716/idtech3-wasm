// Runs the real RB_CalcDeformNormals of tr_shade_calc.c with the real noise
// field (tr_noise.c, rand() redirected to a seeded stream), Q_rsqrt,
// VectorNormalizeFast and R_VaoPackNormal/R_VaoUnpackNormal (all extracted by
// check.py into normals_c.inc) on seeded batches, and prints inputs and
// answers as bit patterns.
#include "stand_in.h"
#include <string.h>

tess_t tess;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
// tr_noise.c is built with rand() redirected here.
int check_rand( void ) { return (int)( next32() & 0x7fffffff ) % ( RAND_MAX + 1 ); }

#include "normals_c.inc"

static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static uint64_t bits64( double f ) { uint64_t u; memcpy( &u, &f, 8 ); return u; }
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 20001 ) - 10000 ) * 0.0137f * scale;
	if ( ( k & 7 ) == 0 ) v = floorf( v );
	if ( ( k & 31 ) == 1 ) v = 0;
	return v;
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	int i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	// Record the draws R_NoiseInit makes: replay the same stream.
	uint64_t saved = state;
	printf( "rand_max %d\ndraws", RAND_MAX );
	for ( i = 0; i < 512; i++ ) printf( " %d", check_rand() );
	printf( "\n" );
	state = saved;
	R_NoiseInit();
	for ( i = 0; i < queries; i++ ) {
		uint32_t k = next32();
		static const float scales[] = { 0.01f, 1.0f, 40.0f };
		float scale = scales[( k >> 4 ) % 3];
		int n = next32() % 12, j, v;
		double t = ( (int)( next32() % 4000001 ) - 1000000 ) * 0.00137;
		deformStage_t ds;
		memset( &ds, 0, sizeof ds );
		ds.deformationWave.amplitude = pick( ( k & 0x100 ) ? 0.01f : 0.2f );
		ds.deformationWave.frequency = pick( 0.1f );
		if ( !( k & 3 ) ) t = floor( t );
		if ( ( k & 0x600 ) == 0 ) ds.deformationWave.amplitude = 0;
		if ( ( k & 0x1800 ) == 0 ) ds.deformationWave.frequency = 0;
		tess.shaderTime = t;
		tess.numVertexes = n;
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 4; j++ ) tess.xyz[v][j] = pick( scale );
			for ( j = 0; j < 4; j++ ) tess.normal[v][j] = (int16_t)( next32() % 65536 );
			if ( ( k >> 24 ) & 1 ) { tess.normal[v][0] = 32767; tess.normal[v][1] = -32768; }
			if ( ( ( k >> 25 ) & 7 ) == 0 ) { tess.normal[v][0] = tess.normal[v][1] = tess.normal[v][2] = 0; }
		}
		printf( "q %d %016llx %08x %08x", n, (unsigned long long)bits64( t ),
			bits( ds.deformationWave.amplitude ), bits( ds.deformationWave.frequency ) );
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.normal[v][j] );
		}
		RB_CalcDeformNormals( &ds );
		printf( " =" );
		for ( v = 0; v < n; v++ ) for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.normal[v][j] );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
