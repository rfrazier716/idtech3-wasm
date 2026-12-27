/* Box on plane side, C arm: BoxOnPlaneSide of qcommon/q_math.c, the C text (the file
   is built here without IDT3_RUST_BOXSIDE). The Rust arm is drive.rs, calling
   render::side_of_box natively (E5 re-root); check.py compares the
   per-case answers and the seen counts. Case generation is unchanged.

   argv: fault (unused here) cases. Prints one answer per case, what was seen, and "done". */
#include "qcommon/q_shared.h"
#include <stdio.h>
#include <stdlib.h>

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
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
/* a coordinate from a small grid, so that ties with a plane happen */
static float grid( void ) { return (float)( (int)( next32() % 9 ) - 4 ) * 16; }

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, kinds[2] = { 0, 0 }, answers[4] = { 0, 0, 0, 0 }, ties = 0, bigBits = 0, notNumber = 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		cplane_t p;
		vec3_t mins, maxs;
		int a;

		memset( &p, 0x5a, sizeof( p ) );
		for ( i = 0; i < 3; i++ ) {
			float x = ( k & 1 ) ? grid() : range( -200, 200 ), y = ( k & 2 ) ? grid() : range( -200, 200 );
			mins[i] = x < y ? x : y;
			maxs[i] = x < y ? y : x;
			if ( ( k >> 20 ) % 50 == 0 ) { float t = mins[i]; mins[i] = maxs[i]; maxs[i] = t; }	// inside out
		}
		VectorClear( p.normal );
		if ( k & 4 ) {					// axial, in the engine's way
			p.type = ( k >> 3 ) % 3;
			p.normal[p.type] = ( k & 0x100 ) ? 1 : -1;
		} else {
			for ( i = 0; i < 3; i++ ) p.normal[i] = range( -1, 1 );
			if ( ( k >> 9 ) % 4 == 0 ) p.normal[ next32() % 3 ] = 0;
			p.type = 3 + ( ( k >> 11 ) % 3 == 0 ? next32() % 3 : 0 );
		}
		p.dist = ( k & 8 ) ? grid() : range( -300, 300 );
		SetPlaneSignbits( &p );
		if ( ( k >> 14 ) % 16 == 0 ) p.signbits = next32() % 256;			// any value, 8 and up too
		if ( ( k >> 14 ) % 16 == 1 ) p.type = next32() % 256;
		if ( ( k >> 18 ) % 20 == 0 ) { float *v[] = { &p.dist, &p.normal[next32() % 3], &mins[next32() % 3], &maxs[next32() % 3] };
			*v[ next32() % 4 ] = odd(); }
		a = BoxOnPlaneSide( mins, maxs, &p );
		printf( "%d %d\n", c, a );
		kinds[ p.type < 3 ]++;
		answers[ a & 3 ]++;
		if ( p.type < 3 && ( p.dist == mins[p.type] || p.dist == maxs[p.type] ) ) ties++;
		if ( p.signbits >= 8 ) bigBits++;
		if ( p.dist != p.dist || mins[0] != mins[0] || maxs[1] != maxs[1] ) notNumber++;
	}
	printf( "seen: slanted, axial, front only, behind only, both, axial tie, sign bits 8 up, not a number: %d %d %d %d %d %d %d %d\n",
		kinds[0], kinds[1], answers[1], answers[2], answers[3], ties, bigBits, notNumber );
	printf( "done\n" );
	return 0;
}
