/* Fog vectors: the C ComputeFogValues of renderergl2/tr_shade.c against the product's,
   which asks rust/render (idt3_rs_fog_values). check.py cuts the function out of
   tr_shade.c twice into fog.inc (c_ComputeFogValues with IDT3_C_FOG, rust_ComputeFogValues
   without).

   argv: fault cases. Prints differences, counts, and "done". Vectors compare bit for bit
   (NaN equal to NaN of any payload). */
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

static int same( const float *a, const float *b, int n ) {
	int i;
	for ( i = 0; i < n; i++ ) {
		if ( a[i] != a[i] && b[i] != b[i] ) continue;
		if ( memcmp( &a[i], &b[i], sizeof( float ) ) ) return 0;
	}
	return 1;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, odds = 0, surfaces = 0;
	static fog_t fogs[3];
	static world_t world;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	world.fogs = fogs;
	tr.world = &world;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec4_t d1, p1, d2, p2;
		float e1 = -7, e2 = -7;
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
		for ( i = 0; i < 4; i++ ) { d1[i] = d2[i] = 111 + i; p1[i] = p2[i] = 222 + i; }
		c_ComputeFogValues( d1, p1, &e1 );
		rust_ComputeFogValues( d2, p2, &e2 );
		if ( !same( d1, d2, 4 ) || !same( p1, p2, 4 ) || !same( &e1, &e2, 1 ) ) {
			if ( ++differences <= 10 )
				printf( "case %d: vectors differ\n", c );
		}
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "odd values: %d\n", odds );
	printf( "with surface: %d\n", surfaces );
	printf( "done\n" );
	return 0;
}
