/* Fog coordinates, C arm: the C RB_CalcFogTexCoords of
   renderergl2/tr_shade_calc.c (IDT3_C_FOG). check.py cuts the function
   out of tr_shade_calc.c into fog.inc. The Rust arm is drive.rs,
   calling rust/render natively with the same case generation.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per case (the coordinates and the sentinel past the
   batch, as float bits, NaN as "nan" whatever its payload), then
   counts and "done". */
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
	static float st1[SHADER_MAX_VERTEXES * 2 + 8];
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	world.fogs = fogs;
	tr.world = &world;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		fog_t *fog = &fogs[1];
		int n = 1 + (int)( ( k >> 12 ) % 12 );

		fog->tcScale = range( 0.0001f, 0.01f );
		fog->hasSurface = ( k & 1 ) ? qtrue : qfalse;
		for ( i = 0; i < 3; i++ ) fog->surface[i] = range( -1, 1 );
		fog->surface[3] = range( -1, 1 ) * 2000;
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
		tess.numVertexes = n;
		for ( i = 0; i < n; i++ ) {
			/* near the surface so both sides of the plane and the cut occur */
			tess.xyz[i][0] = backEnd.or.origin[0] + range( -2000, 2000 );
			tess.xyz[i][1] = backEnd.or.origin[1] + range( -2000, 2000 );
			tess.xyz[i][2] = backEnd.or.origin[2] + range( -2000, 2000 );
			tess.xyz[i][3] = 1;
		}
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 4 ) {
			case 0: backEnd.or.modelMatrix[ next32() % 16 ] = odd(); break;
			case 1: fog->surface[ next32() % 4 ] = odd(); break;
			case 2: tess.xyz[ next32() % n ][ next32() % 3 ] = odd(); break;
			default: fog->tcScale = odd(); break;
			}
		}
		if ( fog->hasSurface ) surfaces++;
		tess.fogNum = 1;

		/* the destination holds a sentinel; past the batch it must stay */
		for ( i = 0; i < n * 2 + 8; i++ ) st1[i] = 333 + i;
		c_RB_CalcFogTexCoords( st1 );
		printf( "%d %d", c, n );
		for ( i = 0; i < n * 2 + 8; i++ ) printFloat( st1[i] );
		printf( "\n" );
	}
	printf( "odd values: %d\n", odds );
	printf( "with surface: %d\n", surfaces );
	printf( "done\n" );
	return 0;
}
