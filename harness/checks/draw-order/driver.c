// Runs the C radix sort of renderergl2/tr_main.c (R_Radix, R_RadixSort,
// extracted by check.py into radix.inc) on seeded draw surface lists and
// prints, per list, the keys and the order the payloads come out in.
#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>

#define Q3_LITTLE_ENDIAN
#define MAX_DRAWSURFS 0x10000
#define ID_INLINE inline
typedef struct { unsigned int sort; int cubemapIndex; void *surface; } drawSurf_t;
#include "radix.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}

static drawSurf_t list[ MAX_DRAWSURFS ];

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int cases = argc > 2 ? atoi( argv[2] ) : 2000;
	int c, i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( c = 0; c < cases; c++ ) {
		uint32_t k = next32();
		int n = ( k & 7 ) == 0 ? (int)( next32() % 4 ) : ( ( k & 7 ) == 1 ? 2000 + (int)( next32() % 3000 ) : (int)( next32() % 300 ) );
		// few distinct values -> many equal keys; sometimes the full range
		int mode = (int)( ( k >> 3 ) & 3 );
		uint32_t pool[ 6 ];
		for ( i = 0; i < 6; i++ ) pool[ i ] = next32();
		printf( "n %d\nkeys", n );
		for ( i = 0; i < n; i++ ) {
			uint32_t key = mode == 0 ? next32() : ( mode == 1 ? pool[ next32() % 6 ] :
				( mode == 2 ? ( pool[ next32() % 6 ] & 0xff00ff00u ) | ( next32() % 3 ) : next32() % 5 ) );
			list[ i ].sort = key;
			list[ i ].cubemapIndex = i;
			list[ i ].surface = (void *)(intptr_t)i;
			printf( " %x", key );
		}
		printf( "\n" );
		R_RadixSort( list, n );
		printf( "order" );
		for ( i = 0; i < n; i++ ) printf( " %d", list[ i ].cubemapIndex );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
