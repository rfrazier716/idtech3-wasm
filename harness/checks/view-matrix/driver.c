/* View matrix: the C R_RotateForViewer (with myGlMultMatrix and
   s_flipMatrix) of renderergl2/tr_main.c, cut out by check.py into
   view.inc (c_RotateForViewer with IDT3_C_VIEWPOINT). This arm
   prints one line per case; drive.rs prints the same lines from
   rust/render, and check.py compares them.

   argv: fault cases (the fault is the Rust arm's; ignored here).
   The line carries the view origin and model matrix bit for bit
   (every not-a-number as one token), and whether the reset origin,
   identity axes and zero transform matrix are as the function left
   them and the view's world orientation is the same copy. */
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

static void printFloat( float v ) {
	unsigned bits;
	memcpy( &bits, &v, sizeof( bits ) );
	if ( v != v ) printf( " nan" );
	else printf( " %08x", bits );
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
	int c, i, odds = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		orientationr_t a, aw;
		int originZero = 1, axisIdentity = 1, transformZero = 1;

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
		for ( i = 0; i < 3; i++ ) { unsigned b; memcpy( &b, &a.origin[i], 4 ); if ( b != 0 ) originZero = 0; }
		for ( i = 0; i < 9; i++ )
			{ unsigned b, wantBits; float want = i / 3 == i % 3 ? 1 : 0; memcpy( &b, &a.axis[i / 3][i % 3], 4 ); memcpy( &wantBits, &want, 4 ); if ( b != wantBits ) axisIdentity = 0; }
		for ( i = 0; i < 16; i++ ) { unsigned b; memcpy( &b, &a.transformMatrix[i], 4 ); if ( b != 0 ) transformZero = 0; }
		printf( "%d", c );
		for ( i = 0; i < 3; i++ ) printFloat( a.viewOrigin[i] );
		for ( i = 0; i < 16; i++ ) printFloat( a.modelMatrix[i] );
		printf( " %d %d %d %d\n", originZero, axisIdentity, transformZero,
			same( (float *)&a, (float *)&aw, sizeof( a ) / sizeof( float ) ) );
	}
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
