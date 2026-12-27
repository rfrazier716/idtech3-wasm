/* Fog vectors, C arm: the C ComputeFogValues of renderergl2/tr_shade.c
   (IDT3_C_FOG). check.py cuts the function out of tr_shade.c into
   fog.inc. The Rust arm is drive.rs, calling rust/render natively
   with the same case generation.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per case (distance, depth and eye depth as float
   bits, NaN as "nan" whatever its payload, sentinels where nothing
   is written), then counts and "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

#include "fog.inc"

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
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, odds = 0, surfaces = 0;
	static fog_t fogs[3];
	static world_t world;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	world.fogs = fogs;
	tr.world = &world;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec4_t d1, p1;
		float e1 = -7;
		fog_t *fog = &fogs[1];

		fog->tcScale = range( 0.0001f, 0.01f );
		fog->hasSurface = ( k & 1 ) ? qtrue : qfalse;
		for ( i = 0; i < 4; i++ ) fog->surface[i] = range( -1, 1 ) * ( i == 3 ? 2000 : 1 );
		for ( i = 0; i < 16; i++ ) backEnd.or.modelMatrix[i] = range( -1, 1 );
		for ( i = 0; i < 3; i++ ) {
			backEnd.or.origin[i] = range( -4000, 4000 );
			backEnd.or.viewOrigin[i] = range( -4000, 4000 );
			backEnd.viewParms.or.origin[i] = range( -4000, 4000 );
		}
		for ( i = 0; i < 9; i++ ) {
			backEnd.or.axis[ i / 3 ][ i % 3 ] = range( -1, 1 );
			backEnd.viewParms.or.axis[ i / 3 ][ i % 3 ] = range( -1, 1 );
		}
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 4 ) {
			case 0: backEnd.or.modelMatrix[ next32() % 16 ] = odd(); break;
			case 1: fog->surface[ next32() % 4 ] = odd(); break;
			case 2: backEnd.or.origin[ next32() % 3 ] = odd(); break;
			default: fog->tcScale = odd(); break;
			}
		}
		if ( fog->hasSurface ) surfaces++;
		tess.fogNum = ( ( k >> 8 ) % 16 == 0 ) ? 0 : 1;

		/* the destination holds a sentinel; what is not written must stay */
		for ( i = 0; i < 4; i++ ) { d1[i] = 111 + i; p1[i] = 222 + i; }
		c_ComputeFogValues( d1, p1, &e1 );
		printf( "%d", c );
		for ( i = 0; i < 4; i++ ) printFloat( d1[i] );
		for ( i = 0; i < 4; i++ ) printFloat( p1[i] );
		printFloat( e1 );
		printf( "\n" );
	}
	printf( "odd values: %d\n", odds );
	printf( "with surface: %d\n", surfaces );
	printf( "done\n" );
	return 0;
}
