/* Lighting colour shift: R_ColorShiftLightingBytes and R_ColorShiftLightingFloats of
   renderergl2/tr_bsp.c, the C reference arm. check.py cuts them out of tr_bsp.c into
   overbright.inc (c_*, without IDT3_RUST_OVERBRIGHT); drive.rs mirrors this case
   generation and answers from rust/render natively. Every line has to be equal.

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

static int	cases;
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
	byte in[4] = { r, g, b, a }, x[4];
	Step( shift );
	c_R_ColorShiftLightingBytes( in, x );
	cases++;
	printf( "b %d %d %d %d %d %d %d %d %d\n", r, g, b, a, shift, x[0], x[1], x[2], x[3] );
	/* in place, as the lightmap loader uses it */
	memcpy( x, in, 4 );
	c_R_ColorShiftLightingBytes( x, x );
	cases++;
	printf( "B %d %d %d %d %d %d %d %d %d\n", r, g, b, a, shift, x[0], x[1], x[2], x[3] );
}

static void ShowFloats( const char *mark, const float *in, const float *x, int shift ) {
	unsigned ib[4], xb[4];
	memcpy( ib, in, sizeof ib ); memcpy( xb, x, sizeof xb );
	printf( "%s %08x %08x %08x %08x %d %08x %08x %08x %08x\n", mark,
		ib[0], ib[1], ib[2], ib[3], shift, xb[0], xb[1], xb[2], xb[3] );
}

static void Floats( float r, float g, float b, float a, int shift ) {
	float in[4] = { r, g, b, a }, x[4];
	Step( shift );
	c_R_ColorShiftLightingFloats( in, x );
	cases++;
	ShowFloats( "f", in, x, shift );
	memcpy( x, in, sizeof x );
	c_R_ColorShiftLightingFloats( x, x );
	cases++;
	ShowFloats( "F", in, x, shift );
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

	printf( "%d cases\n", cases );
	printf( "done\n" );
	return 0;
}
