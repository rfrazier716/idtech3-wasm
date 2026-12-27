/* View frustum: the C R_SetupFrustum of renderergl2/tr_main.c, cut
   out by check.py into frustum.inc (renamed c_SetupFrustum). This
   arm prints one line per case; drive.rs prints the same lines from
   rust/render, and check.py compares them. Planes print bit for
   bit, with every not-a-number as one token, plus type, sign bits,
   pad bytes and the flags.

   argv: fault cases (the fault is the Rust arm's; ignored here).
   Prints what was seen, and "done". */
#include "qcommon/q_shared.h"
#include <stdio.h>
#include <stdlib.h>

#define VPF_FARPLANEFRUSTUM 0x20
typedef struct {
	struct { vec3_t origin; vec3_t axis[3]; } or;
	cplane_t frustum[5];
	int flags;
} viewParms_t;

int	hostFault;

#include "frustum.inc"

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

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, symmetric = 0, offCenter = 0, stereo = 0, far = 0, noFar = 0, notNumber = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		viewParms_t a;
		float xmax = range( 0.1f, 8 ), xmin = -xmax, ymax = range( 0.1f, 8 ), zProj = range( 0.5f, 8 );
		float zFar = ( k & 1 ) ? range( 100, 20000 ) : 0, sep = 0;
		int j;

		memset( &a, 0x5a, sizeof( a ) );
		for ( i = 0; i < 3; i++ ) a.or.origin[i] = range( -4000, 4000 );
		for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = range( -1, 1 );
		if ( k & 2 ) {	// a proper turn: unit axes
			AnglesToAxis( (vec3_t){ range( -90, 90 ), range( -180, 180 ), range( -180, 180 ) }, a.or.axis );
		}
		if ( k & 4 ) xmin = -range( 0.1f, 8 );			// off center
		if ( k & 8 ) sep = range( -2, 2 );				// stereo
		if ( ( k >> 4 ) % 32 == 0 ) { for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = ( i == j ); }	// exact axes, signed zeros stay
		if ( ( k >> 4 ) % 32 == 1 ) { for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = -( i == j ); }
		if ( ( k >> 9 ) % 40 == 0 ) { float *p = &a.or.axis[0][0] + next32() % 9; *p = odd(); }
		if ( ( k >> 9 ) % 40 == 1 ) { float *v[] = { &xmin, &xmax, &ymax, &zProj, &zFar, &sep }; *v[ next32() % 6 ] = odd(); }
		a.flags = 0x1;
		c_SetupFrustum( &a, xmin, xmax, ymax, zProj, zFar, sep );

		printf( "%d %d", c, a.flags );
		for ( i = 0; i < 5; i++ ) {
			for ( j = 0; j < 3; j++ ) printFloat( a.frustum[i].normal[j] );
			printFloat( a.frustum[i].dist );
			printf( " %d %d %d %d", a.frustum[i].type, a.frustum[i].signbits,
				a.frustum[i].pad[0], a.frustum[i].pad[1] );
		}
		printf( "\n" );
		if ( sep != 0 ) stereo++;
		else if ( xmin == -xmax ) symmetric++;
		else offCenter++;
		if ( zFar != 0 ) far++; else noFar++;
		if ( a.frustum[0].dist != a.frustum[0].dist ) notNumber++;
	}
	printf( "seen: symmetric, off center, stereo, far, no far, not a number: %d %d %d %d %d %d\n",
		symmetric, offCenter, stereo, far, noFar, notNumber );
	printf( "done\n" );
	return 0;
}
