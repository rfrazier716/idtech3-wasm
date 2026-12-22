/* Fog fade: the C RB_CalcModulateColorsByFog of renderergl2/tr_shade_calc.c against the product's,
   which asks rust/render (idt3_rs_fog_fade). check.py cuts the function out of tr_shade_calc.c
   twice into fade.inc (c_ with IDT3_C_FOGFADE, rust_ without) and R_FogFactor out of tr_image.c.
   RB_CalcFogTexCoords is replaced here by a list of (s, t) the case chose.

   argv: fault cases. Prints differences, counts, and "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

static float chosen[SHADER_MAX_VERTEXES][2];
void RB_CalcFogTexCoords( float *st ) { memcpy( st, chosen, tess.numVertexes * 2 * sizeof( float ) ); }

#include "fade.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f,
		1.0f / 32, 31.0f / 32, 1.0f / 512, 1.0f / 512 + 1.0f / 64 };
	return v[ next32() % 12 ];
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, odds = 0, faded = 0;
	static unsigned char c1[SHADER_MAX_VERTEXES * 4 + 8], c2[SHADER_MAX_VERTEXES * 4 + 8], c3[SHADER_MAX_VERTEXES * 4 + 8];
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( i = 0; i < FOG_TABLE_SIZE; i++ ) {
		float d = (float)i / ( FOG_TABLE_SIZE - 1 );
		tr.fogTable[i] = sqrtf( d );			/* the shape the renderer fills it with */
	}

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		int n = 1 + (int)( ( k >> 12 ) % 16 );
		tess.numVertexes = n;
		for ( i = 0; i < n; i++ ) {
			chosen[i][0] = range( -0.1f, 1.5f );
			chosen[i][1] = ( next32() % 5 == 0 ) ? range( 0, 1 ) : ( next32() & 1 ? 1.0f / 32 + range( 0, 0.97f ) : 31.0f / 32 );
			if ( next32() % 10 == 0 ) chosen[i][0] = range( 0.0f, 0.2f );
			if ( chosen[i][1] > 1 ) chosen[i][1] = 1;
		}
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			chosen[ next32() % n ][ next32() & 1 ] = odd();
		}
		/* the colors hold random bytes; past the batch they hold a sentinel and must stay */
		for ( i = 0; i < n * 4 + 8; i++ ) c1[i] = c2[i] = i < n * 4 ? (unsigned char)next32() : 77 + i;
		memcpy( c3, c1, n * 4 );
		c_RB_CalcModulateColorsByFog( c1 );
		rust_RB_CalcModulateColorsByFog( c2 );
		if ( memcmp( c1, c2, n * 4 + 8 ) ) {
			if ( ++differences <= 10 )
				printf( "case %d: colors differ\n", c );
		}
		faded += memcmp( c1, c3, n * 4 ) != 0;
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "odd values: %d\n", odds );
	printf( "faded: %d\n", faded );
	printf( "done\n" );
	return 0;
}
