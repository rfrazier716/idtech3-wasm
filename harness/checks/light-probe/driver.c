/* Light probe, C arm: the C R_CubemapForPoint of
   renderergl2/tr_light.c (IDT3_C_LIGHTING), which light probe stands
   for a point. The Rust arm is drive.rs, calling rust/render
   natively with the same case generation.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per case: the answer. Then what was seen and
   "done". */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_local.h"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;
int				qglesMajorVersion = 3;

static cvar_t	zero, cubes;
cvar_t	*r_cubeMapping = &cubes, *r_ambientScale = &zero, *r_directedScale = &zero, *r_debugLight = &zero;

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

#define PROBES 40
static cubemap_t probes[PROBES];

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 100000;
	int seenOff = 0, seenNone = 0, seenFirst = 0, seenLast = 0, seenMiddle = 0, seenTie = 0, seenOdd = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	tr.cubemaps = probes;

	for ( int c = 0; c < cases; c++ ) {
		const unsigned k = next32();
		const float spread = k % 7 == 0 ? 300000.0f : ( k % 3 == 0 ? 20.0f : 3000.0f );
		vec3_t point;
		int answer, i, j;

		tr.numCubemaps = k % 17 == 0 ? 0 : ( k % 19 == 0 ? -3 : (int)( next32() % ( PROBES + 1 ) ) );
		cubes.integer = k % 11 == 0 ? 0 : 1;
		memset( probes, 0x5a, sizeof( probes ) );
		for ( i = 0; i < PROBES; i++ ) {
			for ( j = 0; j < 3; j++ ) probes[i].origin[j] = range( -spread, spread );
			if ( k % 5 == 0 && i > 0 && next32() % 3 == 0 ) VectorCopy( probes[i - 1].origin, probes[i].origin );	// ties
			if ( k % 29 == 0 && next32() % 4 == 0 ) probes[i].origin[ next32() % 3 ] = odd();
		}
		for ( j = 0; j < 3; j++ ) point[j] = range( -spread, spread );
		if ( k % 31 == 0 ) point[ next32() % 3 ] = odd();
		if ( k % 13 == 0 && tr.numCubemaps > 0 ) VectorCopy( probes[ next32() % tr.numCubemaps ].origin, point );	// exactly on one

		answer = R_CubemapForPoint( point );
		if ( !cubes.integer ) seenOff++;
		else if ( answer == 0 ) seenNone++;
		else if ( answer == 1 ) seenFirst++;
		else if ( answer == tr.numCubemaps ) seenLast++;
		else seenMiddle++;
		if ( k % 5 == 0 && answer > 0 ) seenTie++;
		if ( k % 29 == 0 || k % 31 == 0 ) seenOdd++;
		printf( "%d %d\n", c, answer );
	}
	printf( "seen: off, none, first, last, middle, ties, not a number: %d %d %d %d %d %d %d\n",
		seenOff, seenNone, seenFirst, seenLast, seenMiddle, seenTie, seenOdd );
	printf( "done\n" );
	return 0;
}
