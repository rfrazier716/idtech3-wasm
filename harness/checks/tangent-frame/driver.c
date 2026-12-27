/* Triangle surface frames: the C R_CalcTexDirs and R_CalcTangentSpace
   of renderergl2/tr_main.c, cut out by check.py into tangent.inc
   (renamed c_*). This arm prints one line per case; drive.rs prints
   the same lines from rust/render, and check.py compares them.
   Results print bit for bit, with every not-a-number as one token;
   a bitangent nobody asked for prints its marker.

   argv: fault cases (the fault is the Rust arm's; ignored here).
   Prints what was seen, and "done". */
#include "qcommon/q_shared.h"
#include <stdio.h>
#include <stdlib.h>

int	hostFault;

#include "tangent.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f, 1e-20f };
	return v[ next32() % 9 ];
}

static void printFloat( float v ) {
	unsigned bits;
	memcpy( &bits, &v, sizeof( bits ) );
	if ( v != v ) printf( " nan" );
	else printf( " %08x", bits );
}

static void maybeOdd( float *v, int n ) {
	if ( next32() % 24 == 0 ) v[ next32() % n ] = odd();
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, noArea = 0, mirrored = 0, unmirrored = 0, noTangent = 0, notNumber = 0, nobitangent = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec3_t v[3], sdir[2], tdir[2], normal;
		vec2_t w[3];
		vec3_t tan, bi;
		float h;

		for ( i = 0; i < 3; i++ ) {
			v[i][0] = range( -2000, 2000 ); v[i][1] = range( -2000, 2000 ); v[i][2] = range( -2000, 2000 );
			w[i][0] = range( -4, 4 ); w[i][1] = range( -4, 4 );
			maybeOdd( v[i], 3 ); maybeOdd( w[i], 2 );
		}
		switch ( k % 8 ) {
		case 0: w[1][0] = w[0][0]; w[1][1] = w[0][1]; break;				// two corners the same: no area
		case 1: w[2][0] = w[0][0]; w[2][1] = w[0][1]; w[1][0] = w[0][0]; w[1][1] = w[0][1]; break;
		case 2: w[2][0] = 2 * w[1][0] - w[0][0]; w[2][1] = 2 * w[1][1] - w[0][1]; break;	// on a line
		case 3: for ( i = 0; i < 3; i++ ) { w[i][0] = floorf( w[i][0] ) / 8; w[i][1] = floorf( w[i][1] ) / 8; } break;	// grid, exact
		case 4: for ( i = 0; i < 3; i++ ) { v[i][0] = floorf( v[i][0] / 64 ); v[i][1] = floorf( v[i][1] / 64 ); v[i][2] = floorf( v[i][2] / 64 ); } break;
		}
		memset( sdir, 0, sizeof( sdir ) ); memset( tdir, 0, sizeof( tdir ) );
		c_CalcTexDirs( sdir[0], tdir[0], v[0], v[1], v[2], w[0], w[1], w[2] );
		if ( sdir[0][0] == 0 && sdir[0][1] == 0 && sdir[0][2] == 0 ) noArea++;
		if ( sdir[0][0] != sdir[0][0] ) notNumber++;

		/* the frame: sometimes with these directions, sometimes with unrelated ones */
		for ( i = 0; i < 3; i++ ) normal[i] = range( -1, 1 );
		if ( k & 8 ) VectorNormalize( normal );
		if ( k & 16 ) { VectorCopy( sdir[0], sdir[1] ); VectorCopy( tdir[0], tdir[1] ); }
		else for ( i = 0; i < 3; i++ ) { sdir[1][i] = range( -3, 3 ); tdir[1][i] = range( -3, 3 ); }
		if ( ( k >> 5 ) % 8 == 0 ) { VectorCopy( normal, sdir[1] ); VectorScale( sdir[1], range( -2, 2 ), sdir[1] ); }	// along the normal: no tangent
		if ( ( k >> 5 ) % 8 == 1 ) VectorClear( sdir[1] );
		maybeOdd( normal, 3 ); maybeOdd( sdir[1], 3 ); maybeOdd( tdir[1], 3 );
		memset( tan, 0x55, sizeof( tan ) ); memset( bi, 0x55, sizeof( bi ) );
		if ( ( k >> 8 ) % 4 == 0 ) {	// no bitangent wanted
			h = c_CalcTangentSpace( tan, NULL, normal, sdir[1], tdir[1] );
			nobitangent++;
		} else {
			h = c_CalcTangentSpace( tan, bi, normal, sdir[1], tdir[1] );
		}
		if ( h < 0 ) mirrored++; else unmirrored++;
		if ( tan[0] == 0 && tan[1] == 0 && tan[2] == 0 ) noTangent++;

		printf( "%d", c );
		for ( i = 0; i < 3; i++ ) printFloat( sdir[0][i] );
		for ( i = 0; i < 3; i++ ) printFloat( tdir[0][i] );
		for ( i = 0; i < 3; i++ ) printFloat( tan[i] );
		for ( i = 0; i < 3; i++ ) printFloat( bi[i] );
		printFloat( h );
		printf( "\n" );
	}
	printf( "seen: no area, mirrored, not mirrored, no tangent, not a number, no bitangent: %d %d %d %d %d %d\n",
		noArea, mirrored, unmirrored, noTangent, notNumber, nobitangent );
	printf( "done\n" );
	return 0;
}
