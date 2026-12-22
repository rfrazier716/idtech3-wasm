/* Box view: the C R_SetupProjectionOrtho of renderergl2/tr_main.c against the product's, which
   asks rust/render (idt3_rs_projection_box). check.py cuts the function out of tr_main.c twice
   into ortho.inc (c_ with IDT3_C_ORTHO, rust_ without).

   argv: fault cases. Prints differences, counts, and "done". The matrix, the five planes
   (normal, distance, type, signbits) and the flags compare bit for bit (NaN equal to NaN). */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

#include "ortho.inc"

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

static void fill( viewParms_t *v ) {
	memset( v, 0x5a, sizeof( *v ) );
	v->flags = 0x10;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, odds = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec3_t bounds[2];
		viewParms_t a, b;
		float *flat = &bounds[0][0];
		int same_all;

		fill( &a );
		for ( i = 0; i < 3; i++ ) {
			float lo = range( -3000, 3000 ), hi = range( -3000, 3000 );
			bounds[0][i] = ( k & 1 ) ? lo : ( lo < hi ? lo : hi );
			bounds[1][i] = ( k & 1 ) ? hi : ( lo < hi ? hi : lo );
			a.or.origin[i] = range( -6000, 6000 );
		}
		for ( i = 0; i < 9; i++ ) a.or.axis[i / 3][i % 3] = range( -1, 1 );
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 3 ) {
			case 0: flat[ next32() % 6 ] = odd(); break;
			case 1: a.or.axis[ next32() % 3 ][ next32() % 3 ] = odd(); break;
			default: a.or.origin[ next32() % 3 ] = odd(); break;
			}
		}
		b = a;

		c_R_SetupProjectionOrtho( &a, bounds );
		rust_R_SetupProjectionOrtho( &b, bounds );
		same_all = same( a.projectionMatrix, b.projectionMatrix, 16 ) && a.flags == b.flags;
		for ( i = 0; i < 5; i++ ) {
			same_all = same_all && same( a.frustum[i].normal, b.frustum[i].normal, 3 )
				&& same( &a.frustum[i].dist, &b.frustum[i].dist, 1 )
				&& a.frustum[i].type == b.frustum[i].type && a.frustum[i].signbits == b.frustum[i].signbits;
		}
		/* the sixth plane and the rest of the view stay as they were */
		same_all = same_all && !memcmp( &a.frustum[5], &b.frustum[5], sizeof( cplane_t ) );
		if ( !same_all && ++differences <= 10 )
			printf( "case %d differs (m0 %g against %g, d0 %g against %g)\n", c,
				a.projectionMatrix[0], b.projectionMatrix[0], a.frustum[0].dist, b.frustum[0].dist );
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "odd values: %d\n", odds );
	printf( "done\n" );
	return 0;
}
