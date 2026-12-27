/* Spheres, C arm: the C SpheresIntersect and BoundingSphereOfSpheres
   of renderergl2/tr_extramath.c (kept unless IDT3_RUST_SPHERES). The
   Rust arm is drive.rs, calling rust/render natively with the same
   case generation.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per case (the answer of each, floats as bits, NaN
   as "nan" whatever its payload), then what was seen and "done". The
   holding ball starts from a sentinel, which a library that writes
   nothing would leave standing. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "renderergl2/tr_local.h"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;

static unsigned long long state = 0x2545F4914F6CDD1DULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f };
	return v[ next32() % 8 ];
}
static void printFloat( float f ) {
	unsigned bits;
	if ( f != f ) {
		printf( " nan" );
		return;
	}
	memcpy( &bits, &f, sizeof( bits ) );
	printf( " %08x", bits );
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 100000;
	int seenTouch = 0, seenApart = 0, seenEdge = 0, seenInside = 0, seenOdd = 0, seenNegative = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( int c = 0; c < cases; c++ ) {
		const unsigned k = next32();
		const float spread = k % 7 == 0 ? 100000.0f : ( k % 3 == 0 ? 20.0f : 2000.0f );
		vec3_t a, b, mid;
		float r1 = range( 0.0f, spread ), r2 = range( 0.0f, spread ), radius = 0.0f;
		int j, touch;

		for ( j = 0; j < 3; j++ ) { a[j] = range( -spread, spread ); b[j] = range( -spread, spread ); }
		if ( k % 5 == 0 ) { VectorCopy( a, b ); b[ next32() % 3 ] += r1 + r2;	// exactly touching on an axis
			seenEdge++; }
		if ( k % 11 == 0 ) VectorCopy( a, b );								// same place
		if ( k % 13 == 0 ) r2 = 0.0f;
		if ( k % 17 == 0 ) { r1 = -r1; seenNegative++; }
		if ( k % 19 == 0 ) { r2 = -r2; seenNegative++; }
		if ( k % 29 == 0 ) { if ( next32() & 1 ) a[ next32() % 3 ] = odd(); else r1 = odd(); seenOdd++; }
		if ( k % 31 == 0 ) { if ( next32() & 1 ) b[ next32() % 3 ] = odd(); else r2 = odd(); seenOdd++; }

		memset( mid, 0x11, sizeof( mid ) );
		touch = SpheresIntersect( a, r1, b, r2 );
		BoundingSphereOfSpheres( a, r1, b, r2, mid, &radius );
		if ( touch ) seenTouch++; else seenApart++;
		if ( radius >= r1 && radius >= r2 ) seenInside++;
		printf( "%d %d", c, touch );
		for ( j = 0; j < 3; j++ ) printFloat( mid[j] );
		printFloat( radius );
		printf( "\n" );
	}
	printf( "seen: touch, apart, exact edge, holds both, not a number, negative reach: %d %d %d %d %d %d\n",
		seenTouch, seenApart, seenEdge, seenInside, seenOdd, seenNegative );
	printf( "done\n" );
	return 0;
}
