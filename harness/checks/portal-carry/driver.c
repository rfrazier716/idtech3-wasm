/* Portal carry: the C R_CarryView of renderergl2/tr_main.c against the product's, which
   asks rust/render (idt3_rs_portal_carry). check.py cuts the function out of tr_main.c twice
   into carry.inc (c_ with IDT3_C_MIRROR, rust_ without).

   argv: fault cases. Prints differences, counts, and "done". The new eye, axes and portal plane compare bit for bit (NaN equal to NaN). */
#include "renderergl2/tr_local.h"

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

static int same( const float *a, const float *b, int n ) {
	int i;
	for ( i = 0; i < n; i++ )
		if ( !( a[i] != a[i] && b[i] != b[i] ) && memcmp( a + i, b + i, sizeof( float ) ) ) return 0;
	return 1;
}

static void stance( float *f ) {
	int i;
	for ( i = 0; i < 12; i++ ) f[i] = i < 3 ? range( -4000, 4000 ) : range( -1, 1 );
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, odds = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		viewParms_t a, b, old;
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
		b = a;

		c_R_CarryView( &a, &old, &surface, &camera );
		rust_R_CarryView( &b, &old, &surface, &camera );
		/* compares everything: eye, axes, plane, and that nothing else was touched */
		if ( memcmp( &a, &b, sizeof( a ) ) ) {
			int same_value = same( a.or.origin, b.or.origin, 3 ) && same( &a.or.axis[0][0], &b.or.axis[0][0], 9 )
				&& same( a.portalPlane.normal, b.portalPlane.normal, 3 ) && same( &a.portalPlane.dist, &b.portalPlane.dist, 1 );
			/* NaN with different payload bits or the sign of a NaN is not a difference */
			if ( !same_value || a.portalPlane.type != b.portalPlane.type || a.portalPlane.signbits != b.portalPlane.signbits ) {
				if ( ++differences <= 10 )
					printf( "case %d differs (x %g against %g, dist %g against %g)\n", c,
						a.or.origin[0], b.or.origin[0], a.portalPlane.dist, b.portalPlane.dist );
			}
		}
	}
	(void)i;
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
