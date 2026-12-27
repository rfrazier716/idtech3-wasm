/* Picture brightness: the C tables, R_GammaCorrect, R_LightScaleTexture and R_SetColorMappings of
   renderergl2/tr_image.c, the C reference arm. check.py cuts them out of tr_image.c into
   brightness.inc (c_* with IDT3_C_BRIGHTNESS); drive.rs mirrors this case generation and
   answers from rust/render natively. Every line has to be equal.

   argv: fault, extra random settings. For each r_gamma/r_intensity setting (a fixed list with
   out-of-range values, then random ones) the mappings are set; then a hash of the hardware ramp,
   the picture pixels in all four cases (mipmapped or not, display gamma or not) and screenshot
   gamma is printed. */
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

static int	cases;

static unsigned long long Hash( const unsigned char *bytes, int count ) {
	unsigned long long h = 14695981039346656037ULL;
	int i;
	for ( i = 0; i < count; i++ ) h = ( h ^ bytes[i] ) * 1099511628211ULL;
	return h;
}

static void Setting( float g, float in, int salt ) {
	byte a[PIXELS * 4];
	int mip, dev;
	unsigned gb, ib;

	glConfig.deviceSupportsGamma = 1;
	overBright.integer = 1; mapOverBright.integer = 2;
	gammaVar.value = g; intensityVar.value = in;
	c_R_SetColorMappings();
	memcpy( &gb, &gammaVar.value, 4 ); memcpy( &ib, &intensityVar.value, 4 );
	printf( "%d %08x %08x %016llx", salt, gb, ib, Hash( ramp, 256 ) );
	cases++;

	for ( dev = 0; dev < 2; dev++ ) {
		glConfig.deviceSupportsGamma = dev;
		for ( mip = 0; mip < 2; mip++ ) {
			Fill( a, salt );
			c_R_LightScaleTexture( a, 16, PIXELS / 16, !mip );
			printf( " %016llx", Hash( a, sizeof( a ) ) );
			cases++;
		}
	}

	Fill( a, salt );
	c_R_GammaCorrect( a + 1, sizeof( a ) - 2 );
	printf( " %016llx\n", Hash( a, sizeof( a ) ) );
	cases++;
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

	printf( "%d cases\n", cases );
	printf( "settings: %d\n", ramps );
	printf( "done\n" );
	return 0;
}
