/*
 * The checksum a map is known by (Com_BlockChecksum, qcommon/md4.c), which CM_LoadMap
 * reports and servers compare. Linked once with md4.c and once with the product's
 * (RUST: idt3_rs_block_checksum, rust/vfs); every line has to be equal.
 *
 * usage: driver FAULT CASES [map.bsp ...]
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"

#ifdef RUST
unsigned idt3_rs_block_checksum( const void *data, int length );
#define CHECKSUM idt3_rs_block_checksum
#else
#define CHECKSUM Com_BlockChecksum
#endif

int hostFault;

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}

static void fill( unsigned char *buf, int length, int pattern ) {
	for ( int i = 0; i < length; i++ ) {
		buf[i] = pattern == 0 ? 0 : pattern == 1 ? 0xff : (unsigned char)next32();
	}
}

int main( int argc, char **argv ) {
	const int big = 4 << 20;
	int cases = argc > 2 ? atoi( argv[2] ) : 3000;
	int seen[3] = { 0, 0, 0 };	// tail fits one block, tail needs two, whole blocks only
	unsigned char *buf = malloc( big );

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	// Every length up to a few blocks, in three patterns.
	for ( int length = 0; length <= 300; length++ ) {
		for ( int pattern = 0; pattern < 3; pattern++ ) {
			fill( buf, length, pattern );
			printf( "n %d %d %08x\n", length, pattern, CHECKSUM( buf, length ) );
		}
		seen[length % 64 == 0 ? 2 : length % 64 < 56 ? 0 : 1]++;
	}
	// Random lengths, and once a big buffer like a map file.
	for ( int c = 0; c < cases; c++ ) {
		int length = c == 0 ? big : (int)( next32() % ( c % 10 == 0 ? 1 << 20 : 5000 ) );
		fill( buf, length, 2 );
		printf( "r %d %d %08x\n", c, length, CHECKSUM( buf, length ) );
	}
	// The maps of the pack.
	for ( int a = 3; a < argc; a++ ) {
		FILE *f = fopen( argv[a], "rb" );
		long length;
		unsigned char *data;
		if ( !f ) {
			printf( "missing %s\n", argv[a] );
			return 1;
		}
		fseek( f, 0, SEEK_END );
		length = ftell( f );
		fseek( f, 0, SEEK_SET );
		data = malloc( length + 1 );
		if ( fread( data, 1, length, f ) != (size_t)length ) return 1;
		fclose( f );
		printf( "map %s %ld %08x\n", strrchr( argv[a], '/' ) ? strrchr( argv[a], '/' ) + 1 : argv[a],
			length, CHECKSUM( data, (int)length ) );
		free( data );
	}
	printf( "seen: %d %d %d\n", seen[0], seen[1], seen[2] );
	printf( "done\n" );
	return 0;
}
