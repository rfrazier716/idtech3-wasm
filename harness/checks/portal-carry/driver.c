/* Portal carry: the C R_CarryView of renderergl2/tr_main.c, cut out by
   check.py into carry.inc (c_R_CarryView with IDT3_C_MIRROR). This arm
   prints one line per case; drive.rs prints the same lines from
   rust/render, and check.py compares them.

   argv: fault cases (the fault is the Rust arm's; ignored here).
   The new eye, axes and portal plane print bit for bit, with every
   not-a-number as one token, plus the plane type and sign bits and
   whether nothing else in the view was touched. */
#include "renderergl2/tr_local.h"
#include <stddef.h>

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

#include "carry.inc"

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

static void printFloat( float v ) {
	unsigned bits;
	memcpy( &bits, &v, sizeof( bits ) );
	if ( v != v ) printf( " nan" );
	else printf( " %08x", bits );
}

static void stance( float *f ) {
	int i;
	for ( i = 0; i < 12; i++ ) f[i] = i < 3 ? range( -4000, 4000 ) : range( -1, 1 );
}

/* Everything outside the eye, axes and portal plane still holds the marker. */
static int restUntouched( const viewParms_t *a ) {
	const unsigned char *bytes = (const unsigned char *)a;
	size_t i;
	for ( i = 0; i < sizeof( *a ); i++ ) {
		if ( i >= offsetof( viewParms_t, or.origin )
			&& i < offsetof( viewParms_t, or.axis ) + sizeof( a->or.axis ) ) continue;
		if ( i >= offsetof( viewParms_t, portalPlane.normal )
			&& i < offsetof( viewParms_t, portalPlane.dist ) + sizeof( a->portalPlane.dist ) ) continue;
		if ( bytes[i] != 0x77 ) return 0;
	}
	return 1;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, odds = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		viewParms_t a, old;
		orientation_t surface, camera;
		float *sf = (float *)&surface, *cf = (float *)&camera, *of = (float *)&old.or;

		memset( &old, 0x5a, sizeof( old ) );
		stance( of ); stance( sf ); stance( cf );
		if ( ( k & 1 ) ) memcpy( cf, sf, sizeof( surface ) );	/* a mirror: both alike */
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 3 ) {
			case 0: of[ next32() % 12 ] = odd(); break;
			case 1: sf[ next32() % 12 ] = odd(); break;
			default: cf[ next32() % 12 ] = odd(); break;
			}
		}
		memset( &a, 0x77, sizeof( a ) );

		c_R_CarryView( &a, &old, &surface, &camera );
		printf( "%d", c );
		for ( i = 0; i < 3; i++ ) printFloat( a.or.origin[i] );
		for ( i = 0; i < 9; i++ ) printFloat( a.or.axis[i / 3][i % 3] );
		for ( i = 0; i < 3; i++ ) printFloat( a.portalPlane.normal[i] );
		printFloat( a.portalPlane.dist );
		printf( " %d %d %d\n", a.portalPlane.type, a.portalPlane.signbits, restUntouched( &a ) );
	}
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
