/* View frustum: the C R_SetupFrustum of renderergl2/tr_main.c against the product's, which asks
   rust/render (idt3_rs_view_planes). check.py cuts both texts out of tr_main.c and tr_frustum_rust.c into frustum.inc
   (renamed c_* and rust_*). Planes are compared bit for bit (all not-a-numbers count as equal).

   argv: fault cases. Prints differences, what was seen, and "done". */
#include "qcommon/q_shared.h"
#include <stdio.h>
#include <stdlib.h>

#define VPF_FARPLANEFRUSTUM 0x20
typedef struct {
	struct { vec3_t origin; vec3_t axis[3]; } or;
	cplane_t frustum[5];
	int flags;
} viewParms_t;

int	hostFault;

#include "frustum.inc"

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f, 1e-20f };
	return v[ next32() % 9 ];
}

static int same( const void *a, const void *b, int n ) {
	const float *x = a, *y = b;
	int i;
	for ( i = 0; i < n; i++ ) {
		unsigned p, q;
		memcpy( &p, x + i, 4 ); memcpy( &q, y + i, 4 );
		if ( p != q && !( x[i] != x[i] && y[i] != y[i] ) ) return 0;
	}
	return 1;
}

static int samePlane( const cplane_t *a, const cplane_t *b ) {
	return same( a->normal, b->normal, 3 ) && same( &a->dist, &b->dist, 1 )
		&& a->type == b->type && a->signbits == b->signbits;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, symmetric = 0, offCenter = 0, stereo = 0, far = 0, noFar = 0, notNumber = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		viewParms_t a, b;
		float xmax = range( 0.1f, 8 ), xmin = -xmax, ymax = range( 0.1f, 8 ), zProj = range( 0.5f, 8 );
		float zFar = ( k & 1 ) ? range( 100, 20000 ) : 0, sep = 0;
		int j;

		memset( &a, 0x5a, sizeof( a ) );
		for ( i = 0; i < 3; i++ ) a.or.origin[i] = range( -4000, 4000 );
		for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = range( -1, 1 );
		if ( k & 2 ) {	// a proper turn: unit axes
			AnglesToAxis( (vec3_t){ range( -90, 90 ), range( -180, 180 ), range( -180, 180 ) }, a.or.axis );
		}
		if ( k & 4 ) xmin = -range( 0.1f, 8 );			// off center
		if ( k & 8 ) sep = range( -2, 2 );				// stereo
		if ( ( k >> 4 ) % 32 == 0 ) { for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = ( i == j ); }	// exact axes, signed zeros stay
		if ( ( k >> 4 ) % 32 == 1 ) { for ( i = 0; i < 3; i++ ) for ( j = 0; j < 3; j++ ) a.or.axis[i][j] = -( i == j ); }
		if ( ( k >> 9 ) % 40 == 0 ) { float *p = &a.or.axis[0][0] + next32() % 9; *p = odd(); }
		if ( ( k >> 9 ) % 40 == 1 ) { float *v[] = { &xmin, &xmax, &ymax, &zProj, &zFar, &sep }; *v[ next32() % 6 ] = odd(); }
		b = a;
		a.flags = b.flags = 0x1;
		c_SetupFrustum( &a, xmin, xmax, ymax, zProj, zFar, sep );
		rust_SetupFrustum( &b, xmin, xmax, ymax, zProj, zFar, sep );

		{
			int ok = a.flags == b.flags;
			for ( i = 0; i < 5; i++ ) {
				if ( i == 4 && zFar == 0 ) ok &= !memcmp( &a.frustum[4], &b.frustum[4], sizeof( cplane_t ) );
				else ok &= samePlane( &a.frustum[i], &b.frustum[i] );
			}
			if ( !ok && ++differences <= 10 ) printf( "case %d: frustum differs\n", c );
		}
		if ( sep != 0 ) stereo++;
		else if ( xmin == -xmax ) symmetric++;
		else offCenter++;
		if ( zFar != 0 ) far++; else noFar++;
		if ( a.frustum[0].dist != a.frustum[0].dist ) notNumber++;
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "seen: symmetric, off center, stereo, far, no far, not a number: %d %d %d %d %d %d\n",
		symmetric, offCenter, stereo, far, noFar, notNumber );
	printf( "done\n" );
	return 0;
}
