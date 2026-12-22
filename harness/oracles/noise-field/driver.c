// Runs the C noise field (renderercommon/tr_noise.c) on a seeded stream of
// draws and queries and prints every answer as bit patterns.
#include "tr_common.h"
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#include <stdlib.h>

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
// tr_noise.c is built with rand() redirected here.
int oracle_rand( void ) { return (int)( next32() & 0x7fffffff ) % ( RAND_MAX + 1 ); }

static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static uint64_t bits64( double f ) { uint64_t u; memcpy( &u, &f, 8 ); return u; }

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 100000;
	int i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	// Record the draws R_NoiseInit makes: replay the same stream.
	uint64_t saved = state;
	printf( "rand_max %d\ndraws", RAND_MAX );
	for ( i = 0; i < 512; i++ ) printf( " %d", oracle_rand() );
	printf( "\n" );
	state = saved;
	R_NoiseInit();
	for ( i = 0; i < queries; i++ ) {
		uint32_t k = next32();
		float scale = ( k & 1 ) ? 1.0f : ( ( k & 2 ) ? 0.01f : 64.0f );
		float x = ( (int)( next32() % 20001 ) - 10000 ) * 0.0123f * scale;
		float y = ( (int)( next32() % 20001 ) - 10000 ) * 0.0345f * scale;
		float z = ( (int)( next32() % 20001 ) - 10000 ) * 0.0071f * scale;
		double t = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.00137;
		if ( !( k & 12 ) ) { x = floorf( x ); y = floorf( y ); z = floorf( z ); t = floor( t ); }
		printf( "q %08x %08x %08x %016llx %08x\n", bits( x ), bits( y ), bits( z ),
			(unsigned long long)bits64( t ), bits( R_NoiseGet4f( x, y, z, t ) ) );
	}
	printf( "done\n" );
	return 0;
}
