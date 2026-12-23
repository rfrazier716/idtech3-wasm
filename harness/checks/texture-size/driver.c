/*
 * NextPowerOfTwo of renderergl2/tr_extramath.c. Linked once with the C code and once
 * with the product's (IDT3_RUST_ROUNDUP, asking rust/render); every line has to be equal.
 * Sizes stop at 2^30: past it the C loop wraps round and never ends.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_local.h"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;

static unsigned long long state = 0x1234567ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 100000;
	int seenBelow = 0, seenExact = 0, seenBetween = 0, seenBig = 0, seenTop = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( int c = 0; c < cases; c++ ) {
		const unsigned k = next32();
		int size;

		if ( c < 40 ) size = c - 8;							// -8 .. 31 in order
		else if ( k % 7 == 0 ) size = 1 << ( next32() % 31 );	// exactly a power, up to 2^30
		else if ( k % 7 == 1 ) size = ( 1 << ( next32() % 31 ) ) + ( (int)( next32() % 3 ) - 1 );	// beside one
		else if ( k % 7 == 2 ) size = -(int)( next32() % 1000 );
		else if ( k % 7 == 3 ) size = (int)( next32() % ( 1u << 30 ) ) + 1;
		else size = (int)( next32() % 5000 );					// picture sizes
		if ( size > ( 1 << 30 ) ) size = 1 << 30;
		if ( size < 1 ) seenBelow++;
		else if ( ( size & ( size - 1 ) ) == 0 ) seenExact++;
		else seenBetween++;
		if ( size > 65536 ) seenBig++;
		if ( size > ( 1 << 29 ) ) seenTop++;
		printf( "%d %d %d\n", c, size, NextPowerOfTwo( size ) );
	}
	printf( "seen: below one, exact, between, huge, above 2^29: %d %d %d %d %d\n",
		seenBelow, seenExact, seenBetween, seenBig, seenTop );
	printf( "done\n" );
	return 0;
}
