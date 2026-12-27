/* Half float, C arm: the C FloatToHalf and HalfToFloat of
   renderergl2/tr_extramath.c (kept unless IDT3_RUST_HALF). The Rust
   arm is drive.rs, calling rust/render natively with the same case
   generation. Floats go in and out as their bits, so NaN and signed
   zero are compared too.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per float and per half, then counts and "done". */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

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

static unsigned bitsOf( float f ) { unsigned u; memcpy( &u, &f, 4 ); return u; }
static float floatOf( unsigned u ) { float f; memcpy( &f, &u, 4 ); return f; }

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 100000;
	int seenZero = 0, seenTiny = 0, seenHuge = 0, seenNeg = 0, seenSpecial = 0, seenOrdinary = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( int c = 0; c < cases; c++ ) {
		const unsigned k = next32();
		unsigned bits;
		float f;

		if ( c < 8 ) bits = ( c & 1 ? 0x80000000u : 0 ) | ( c >> 1 ) * 0x3f800000u / 3;	// zeros, ones
		else if ( k % 6 == 0 ) bits = next32() << 8 ^ next32();					// any bits at all
		else if ( k % 6 == 1 ) bits = ( next32() & 0x807fffffu ) | ( ( 90 + next32() % 30 ) << 23 );	// near the small end
		else if ( k % 6 == 2 ) bits = ( next32() & 0x807fffffu ) | ( ( 135 + next32() % 25 ) << 23 );	// near the big end
		else if ( k % 6 == 3 ) bits = ( next32() & 0x807fffffu ) | ( ( 0xff * ( next32() & 1 ) ) << 23 );	// zero/inf/nan exponents
		else bits = bitsOf( ( (int)( next32() % 20001 ) - 10000 ) / 256.0f );			// ordinary values
		f = floatOf( bits );
		{
			unsigned e = bits >> 23 & 0xff;
			if ( ( bits & 0x7fffffff ) == 0 ) seenZero++;
			else if ( e < 113 ) seenTiny++;
			else if ( e > 142 && e != 255 ) seenHuge++;
			else if ( e == 255 ) seenSpecial++;
			else seenOrdinary++;
			if ( bits >> 31 ) seenNeg++;
		}
		printf( "f %d %08x %04x\n", c, bits, FloatToHalf( f ) );
	}
	for ( int h = 0; h < 65536; h++ ) {
		printf( "h %d %08x\n", h, bitsOf( HalfToFloat( (unsigned short)h ) ) );
	}
	printf( "seen: zero, tiny, huge, negative, inf or nan, ordinary: %d %d %d %d %d %d\n",
		seenZero, seenTiny, seenHuge, seenNeg, seenSpecial, seenOrdinary );
	printf( "done\n" );
	return 0;
}
