/* Lighting colour shift: R_ColorShiftLightingBytes and R_ColorShiftLightingFloats of
   renderergl2/tr_bsp.c against the product's, which ask rust/render (idt3_rs_overbright_*).
   check.py cuts them out of tr_bsp.c twice into overbright.inc (c_* without IDT3_RUST_OVERBRIGHT,
   rust_* with).

   argv: fault, extra random cases. Bytes: every red value against a spread of green, blue and
   alpha values, for steps -2 to 3 (bit for bit). Floats: a grid and random colours, same steps. */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
glconfig_t	glConfig;
int	hostFault;

static cvar_t	mapBits;
cvar_t	*r_mapOverBrightBits = &mapBits;

#include "overbright.inc"

static int	cases, differences;
static unsigned	seed = 1;

static int Next( void ) {
	seed = seed * 1103515245u + 12345u;
	return ( seed >> 16 ) & 0x7fff;
}

static void Step( int shift ) {
	tr.overbrightBits = 0;
	mapBits.integer = shift;
}

static void Bytes( int r, int g, int b, int a, int shift ) {
	byte in[4] = { r, g, b, a }, x[4], y[4];
	Step( shift );
	c_R_ColorShiftLightingBytes( in, x );
	rust_R_ColorShiftLightingBytes( in, y );
	cases++;
	if ( memcmp( x, y, 4 ) && ++differences <= 10 )
		printf( "bytes differ for %d %d %d %d step %d\n", r, g, b, a, shift );
	/* in place, as the lightmap loader uses it */
	memcpy( x, in, 4 ); memcpy( y, in, 4 );
	c_R_ColorShiftLightingBytes( x, x );
	rust_R_ColorShiftLightingBytes( y, y );
	cases++;
	if ( memcmp( x, y, 4 ) && ++differences <= 10 )
		printf( "in-place bytes differ for %d %d %d %d step %d\n", r, g, b, a, shift );
}

static void Floats( float r, float g, float b, float a, int shift ) {
	float in[4] = { r, g, b, a }, x[4], y[4];
	Step( shift );
	c_R_ColorShiftLightingFloats( in, x );
	rust_R_ColorShiftLightingFloats( in, y );
	cases++;
	if ( memcmp( x, y, sizeof x ) && ++differences <= 10 )
		printf( "floats differ for %g %g %g %g step %d\n", r, g, b, a, shift );
	memcpy( x, in, sizeof x ); memcpy( y, in, sizeof y );
	c_R_ColorShiftLightingFloats( x, x );
	rust_R_ColorShiftLightingFloats( y, y );
	cases++;
	if ( memcmp( x, y, sizeof x ) && ++differences <= 10 )
		printf( "in-place floats differ for %g %g %g %g step %d\n", r, g, b, a, shift );
}

int main( int argc, char **argv ) {
	static const int levels[] = { 0, 1, 2, 63, 64, 100, 127, 128, 129, 200, 254, 255 };
	int extra = argc > 2 ? atoi( argv[2] ) : 0;
	int i, j, k, r, shift, n = ARRAY_LEN( levels );

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( shift = -2; shift <= 3; shift++ ) {
		for ( r = 0; r < 256; r++ )
			for ( j = 0; j < n; j++ )
				for ( k = 0; k < n; k += 3 )
					Bytes( r, levels[j], levels[k], levels[( j + k ) % n], shift );
		for ( i = 0; i < n; i++ )
			for ( j = 0; j < n; j++ )
				for ( k = 0; k < n; k++ )
					Floats( levels[i], levels[j] * 0.5f, levels[k] * 1.5f, i * 7.0f, shift );
		for ( i = 0; i < extra; i++ )
			Floats( Next() / 128.0f, Next() / 64.0f, Next() / 32.0f, Next() / 100.0f, shift );
	}

	printf( "%d cases, %d differences\n", cases, differences );
	printf( "done\n" );
	return 0;
}
