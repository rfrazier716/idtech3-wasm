/* Picture brightness: the C tables, R_GammaCorrect, R_LightScaleTexture and R_SetColorMappings of
   renderergl2/tr_image.c against the product's, which ask rust/render (idt3_rs_brightness_*).
   check.py cuts them out of tr_image.c twice into brightness.inc (c_* with IDT3_C_BRIGHTNESS,
   rust_* without).

   argv: fault, extra random settings. For each r_gamma/r_intensity setting (a fixed list with
   out-of-range values, then random ones) both sides set their mappings; then the hardware ramp,
   the picture pixels in all four cases (mipmapped or not, display gamma or not) and screenshot
   gamma are compared bit for bit. */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
glconfig_t	glConfig;
int	hostFault;

static cvar_t	gammaVar, intensityVar, overBright, mapOverBright;
cvar_t	*r_gamma = &gammaVar, *r_intensity = &intensityVar;
cvar_t	*r_overBrightBits = &overBright, *r_mapOverBrightBits = &mapOverBright;

static unsigned char	ramp[256];
static int	ramps;

void GLimp_SetGamma( unsigned char red[256], unsigned char green[256], unsigned char blue[256] ) {
	memcpy( ramp, red, 256 );
	ramps++;
}

static void CvarSet( const char *name, const char *value ) {
	cvar_t *v = !strcmp( name, "r_gamma" ) ? r_gamma : !strcmp( name, "r_intensity" ) ? r_intensity : NULL;
	if ( v ) {
		v->value = atof( value );
	}
}

#include "brightness.inc"

#define PIXELS 256

static void Fill( byte *rgba, int salt ) {
	int i;
	for ( i = 0; i < PIXELS; i++ ) {
		rgba[i * 4 + 0] = i;
		rgba[i * 4 + 1] = 255 - i;
		rgba[i * 4 + 2] = ( i * 7 + salt ) & 255;
		rgba[i * 4 + 3] = ( i * 13 + salt ) & 255;
	}
}

static int	cases, differences;

static void Differs( int same, const char *what, float g, float in ) {
	cases++;
	if ( !same && ++differences <= 10 ) {
		printf( "%s differs at r_gamma %g r_intensity %g\n", what, g, in );
	}
}

static void Setting( float g, float in, int salt ) {
	byte a[PIXELS * 4], b[PIXELS * 4], rampC[256];
	int mip, dev;

	glConfig.deviceSupportsGamma = 1;
	overBright.integer = 1; mapOverBright.integer = 2;
	gammaVar.value = g; intensityVar.value = in;
	c_R_SetColorMappings();
	memcpy( rampC, ramp, 256 );
	gammaVar.value = g; intensityVar.value = in;
	rust_R_SetColorMappings();
	Differs( !memcmp( rampC, ramp, 256 ), "hardware ramp", g, in );

	for ( dev = 0; dev < 2; dev++ ) {
		glConfig.deviceSupportsGamma = dev;
		for ( mip = 0; mip < 2; mip++ ) {
			Fill( a, salt ); Fill( b, salt );
			c_R_LightScaleTexture( a, 16, PIXELS / 16, !mip );
			rust_R_LightScaleTexture( b, 16, PIXELS / 16, !mip );
			Differs( !memcmp( a, b, sizeof( a ) ), mip ? ( dev ? "mipmapped picture, display gamma" : "mipmapped picture" )
				: ( dev ? "picture, display gamma" : "picture" ), g, in );
		}
	}

	Fill( a, salt ); Fill( b, salt );
	c_R_GammaCorrect( a + 1, sizeof( a ) - 2 );
	rust_R_GammaCorrect( b + 1, sizeof( b ) - 2 );
	Differs( !memcmp( a, b, sizeof( a ) ), "screenshot", g, in );
}

int main( int argc, char **argv ) {
	static const float gammas[] = { -1, 0, 0.3f, 0.5f, 0.7f, 0.8f, 1, 1.1f, 1.2f, 1.3f, 1.5f, 1.6f, 1.7f, 2, 2.2f, 2.5f, 2.8f, 3, 3.5f, 9 };
	static const float intensities[] = { -2, 0, 0.5f, 1, 1.1f, 1.25f, 1.3f, 1.5f, 1.7f, 2, 2.5f, 3, 4, 300 };
	int extra = argc > 2 ? atoi( argv[2] ) : 0;
	int i, j, salt = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	ri.Cvar_Set = CvarSet;

	for ( i = 0; i < ARRAY_LEN( gammas ); i++ )
		for ( j = 0; j < ARRAY_LEN( intensities ); j++ )
			Setting( gammas[i], intensities[j], salt++ );
	srand( 1337 );
	for ( i = 0; i < extra; i++ )
		Setting( 0.4f + 2.7f * rand() / RAND_MAX, 0.8f + 3.0f * rand() / RAND_MAX, salt++ );

	printf( "%d cases, %d differences\n", cases, differences );
	printf( "settings: %d\n", ramps / 2 );
	printf( "done\n" );
	return 0;
}
