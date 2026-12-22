/* Picture shrinking: ResampleTexture, R_MipMapsRGB and R_MipMapNormalHeight of
   renderergl2/tr_image.c against the product's, which ask rust/render (idt3_rs_halver_*,
   idt3_rs_picture_stretch). check.py cuts them out of tr_image.c twice into shrink.inc
   (c_* with IDT3_C_SHRINK, rust_* without).

   argv: fault, extra random cases. Colour and normal-map halving over even, odd, thin and
   single-pixel sizes, with patterned and random pixels; stretching between many sizes, up and
   down. Every byte of the buffer is compared, including what lies past the halved picture. */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
glconfig_t	glConfig;
int	hostFault;

static Q_NO_RETURN void QDECL Error( int level, const char *fmt, ... ) {
	printf( "ri.Error called\n" );
	exit( 1 );
}

#include "shrink.inc"

#define MAXSIDE 72
#define MAXBYTES ( MAXSIDE * MAXSIDE * 4 )

static int	cases, differences;
static unsigned	seed = 1;

static int Next( void ) {
	seed = seed * 1103515245u + 12345u;
	return ( seed >> 16 ) & 0x7fff;
}

static void Fill( byte *rgba, int bytes, int pattern ) {
	int i;
	for ( i = 0; i < bytes; i++ ) {
		switch ( pattern ) {
		case 0: rgba[i] = Next() & 255; break;
		case 1: rgba[i] = 0; break;
		case 2: rgba[i] = 255; break;
		case 3: rgba[i] = ( i / 4 ) & 1 ? 255 : 0; break;					/* checkerboard columns */
		case 4: rgba[i] = ( i & 3 ) == 2 ? 255 : ( i & 3 ) == 3 ? i : 128; break;	/* flat normals */
		default: rgba[i] = ( i * 37 + pattern ) & 255; break;
		}
	}
}

static void Differs( int same, const char *what, int w, int h, int pattern ) {
	cases++;
	if ( !same && ++differences <= 10 ) {
		printf( "%s differs at %dx%d, pattern %d\n", what, w, h, pattern );
	}
}

static void Halving( int w, int h, int pattern ) {
	static byte src[MAXBYTES], a[MAXBYTES], b[MAXBYTES];
	int bytes = w * h * 4, swizzle;

	Fill( src, bytes, pattern );
	memcpy( a, src, bytes ); memcpy( b, src, bytes );
	c_R_MipMapsRGB( a, w, h );
	rust_R_MipMapsRGB( b, w, h );
	Differs( !memcmp( a, b, bytes ), "colour halving", w, h, pattern );

	for ( swizzle = 0; swizzle < 2; swizzle++ ) {
		memcpy( a, src, bytes ); memcpy( b, src, bytes );
		c_R_MipMapNormalHeight( a, a, w, h, swizzle );
		rust_R_MipMapNormalHeight( b, b, w, h, swizzle );
		Differs( !memcmp( a, b, bytes ), swizzle ? "swizzled normal halving" : "normal halving", w, h, pattern );
	}
}

static void Stretching( int fw, int fh, int tw, int th, int pattern ) {
	static byte src[MAXBYTES], a[MAXBYTES], b[MAXBYTES];
	int bytes = tw * th * 4;

	Fill( src, fw * fh * 4, pattern );
	memset( a, 7, bytes ); memset( b, 7, bytes );
	c_ResampleTexture( src, fw, fh, a, tw, th );
	rust_ResampleTexture( src, fw, fh, b, tw, th );
	Differs( !memcmp( a, b, bytes ), "stretch", fw * 1000 + fh, tw * 1000 + th, pattern );
}

int main( int argc, char **argv ) {
	static const int sides[] = { 1, 2, 3, 4, 5, 7, 8, 9, 15, 16, 17, 32, 33, 64 };
	int extra = argc > 2 ? atoi( argv[2] ) : 0;
	int i, j, p, n = ARRAY_LEN( sides );

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	ri.Error = Error;

	for ( i = 0; i < n; i++ )
		for ( j = 0; j < n; j++ )
			for ( p = 0; p < 7; p++ )
				Halving( sides[i], sides[j], p );
	for ( i = 0; i < n; i++ )
		for ( j = 0; j < n; j++ ) {
			/* to the next power of two (the ScaleToPower2 use), to the one below, and to half */
			int tw = 1, th = 1;
			while ( tw < sides[i] ) tw <<= 1;
			while ( th < sides[j] ) th <<= 1;
			for ( p = 0; p < 3; p++ ) {
				Stretching( sides[i], sides[j], tw, th, p * 5 );
				Stretching( sides[i], sides[j], MAX( 1, tw >> 1 ), MAX( 1, th >> 1 ), p * 5 );
				Stretching( sides[i], sides[j], MAX( 1, sides[i] / 2 ), MAX( 1, sides[j] / 2 ), p * 5 );
			}
		}
	for ( i = 0; i < extra; i++ ) {
		int w = 1 + Next() % MAXSIDE, h = 1 + Next() % MAXSIDE;
		Halving( w, h, 0 );
		Stretching( w, h, 1 + Next() % MAXSIDE, 1 + Next() % MAXSIDE, 0 );
	}

	printf( "%d cases, %d differences\n", cases, differences );
	printf( "done\n" );
	return 0;
}
