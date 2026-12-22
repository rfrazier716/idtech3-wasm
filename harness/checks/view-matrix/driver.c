/* View matrix: the C R_RotateForViewer (with myGlMultMatrix and s_flipMatrix) of
   renderergl2/tr_main.c against the product's, which asks rust/render
   (idt3_rs_view_matrix). check.py cuts the function out of tr_main.c twice into view.inc
   (c_RotateForViewer with IDT3_C_VIEWPOINT, rust_RotateForViewer without).

   argv: fault cases. Prints differences, counts, and "done". tr.or and
   tr.viewParms.world compare bit for bit (NaN equal to NaN of any payload). */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
int	hostFault;

#include "view.inc"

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
	int c, i, differences = 0, odds = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		orientationr_t a, aw, b, bw;

		Com_Memset( &tr, 0x5a, sizeof( tr ) );
		for ( i = 0; i < 3; i++ ) tr.viewParms.or.origin[i] = range( -4000, 4000 );
		for ( i = 0; i < 9; i++ ) tr.viewParms.or.axis[ i / 3 ][ i % 3 ] = range( -1, 1 );
		if ( k % 4 == 0 ) {	// the axes of a real camera: unit and apart
			Com_Memset( tr.viewParms.or.axis, 0, sizeof( tr.viewParms.or.axis ) );
			tr.viewParms.or.axis[0][ next32() % 3 ] = 1;
			tr.viewParms.or.axis[1][ ( next32() % 2 ) ? 1 : 2 ] = 1;
			tr.viewParms.or.axis[2][0] = 1;
		}
		if ( ( k >> 2 ) % 32 == 0 ) {
			odds++;
			if ( next32() % 2 ) tr.viewParms.or.origin[ next32() % 3 ] = odd();
			else tr.viewParms.or.axis[ next32() % 3 ][ next32() % 3 ] = odd();
		}

		c_RotateForViewer();
		a = tr.or; aw = tr.viewParms.world;
		{ viewParms_t keep = tr.viewParms; Com_Memset( &tr.or, 0x5a, sizeof( tr.or ) ); tr.viewParms = keep; }
		rust_RotateForViewer();
		b = tr.or; bw = tr.viewParms.world;
		if ( !same( (float *)&a, (float *)&b, sizeof( a ) / sizeof( float ) ) ||
			!same( (float *)&aw, (float *)&bw, sizeof( aw ) / sizeof( float ) ) ) {
			if ( ++differences <= 10 )
				printf( "case %d: orientation differs\n", c );
		}
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
