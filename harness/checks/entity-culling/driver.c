/*
 * Asks the renderer's R_CullBox, R_CullLocalBox, R_CullPointAndRadius(Ex) and
 * R_CullLocalPointAndRadius about many random views, boxes and balls, and
 * prints a line per hundred answers. Linked once with the C code of tr_main.c
 * (IDT3_C_CULL) and once with the Rust one; the lines have to be equal.
 *
 * usage: driver FAULT QUERIES
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_main.c"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;
int				qglesMajorVersion = 3;
cvar_t			*r_nocull;

static uint64_t	state = 88172645463325252ull;

static uint32_t Next( void ) {
	state ^= state << 13;
	state ^= state >> 7;
	state ^= state << 17;
	return (uint32_t)( state >> 16 );
}

static float Unit( void ) { return Next() / 4294967296.0f; }
static float Range( float low, float high ) { return low + ( high - low ) * Unit(); }
// Mostly modest, sometimes beyond ClearBounds' 99999, sometimes exact.
static float Coordinate( void ) {
	switch ( Next() % 8 ) {
	case 0: return Range( -200000, 200000 );
	case 1: return (float)( (int)( Next() % 9 ) - 4 ) * 16;
	default: return Range( -300, 300 );
	}
}

static void RandomPlane( cplane_t *plane ) {
	memset( plane, 0, sizeof( *plane ) );
	if ( Next() % 4 == 0 ) {	// axial, as a box test treats them differently
		plane->normal[Next() % 3] = Next() % 2 ? 1 : -1;
	} else {
		for ( int i = 0; i < 3; i++ ) plane->normal[i] = Range( -1, 1 );
		VectorNormalize( plane->normal );
	}
	plane->dist = Next() % 4 ? Range( -150, 150 ) : (float)( (int)( Next() % 7 ) - 3 ) * 32;
	SetPlaneSignbits( plane );
	plane->type = PLANE_NON_AXIAL;	// as R_SetupFrustum sets them
}

static void RandomPose( void ) {
	for ( int i = 0; i < 3; i++ ) tr.or.origin[i] = Coordinate();
	if ( Next() % 5 == 0 ) {	// scaled, as for models with a scale
		for ( int i = 0; i < 3; i++ )
			for ( int j = 0; j < 3; j++ ) tr.or.axis[i][j] = Range( -2, 2 );
	} else {
		vec3_t angles = { Range( 0, 360 ), Range( 0, 360 ), Range( 0, 360 ) };
		AnglesToAxis( angles, tr.or.axis );
	}
}

static void RandomBounds( vec3_t b[2] ) {
	for ( int i = 0; i < 3; i++ ) {
		float a = Coordinate(), c = Next() % 6 ? a + Range( 0, 200 ) : Range( -50, 50 );

		b[0][i] = a < c ? a : c;
		b[1][i] = a < c ? c : a;
	}
	if ( Next() % 20 == 0 ) b[0][Next() % 3] = b[1][Next() % 3] = 0;
}

static float Radius( void ) {
	switch ( Next() % 6 ) {
	case 0: return 0;
	case 1: return (float)( Next() % 4 ) * 16;
	default: return Range( 0, 200 );
	}
}

static uint64_t	hash;
static int		counts[3][5];

static int verbose;

static void Take( int kind, int answer ) {
	if ( verbose ) printf( " %d", answer );
	counts[kind][answer]++;
	hash = ( hash ^ ( answer + 1 ) ) * 1099511628211ull;
}

int main( int argc, char **argv ) {
	static cvar_t	noCull;
	int				queries = argc > 2 ? atoi( argv[2] ) : 100000;
	int				from = argc > 3 ? atoi( argv[3] ) : -1;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	r_nocull = &noCull;
	for ( int q = 0; q < queries; q++ ) {
		cplane_t	planes[5];
		vec3_t		bounds[2], point;
		float		radius;
		int			numPlanes = Next() % 2 ? 4 : 5;

		for ( int i = 0; i < 5; i++ ) RandomPlane( &planes[i] );
		memcpy( tr.viewParms.frustum, planes, sizeof( planes ) );
		tr.viewParms.flags = numPlanes == 5 ? VPF_FARPLANEFRUSTUM : 0;
		noCull.integer = Next() % 10 == 0;
		RandomPose();
		RandomBounds( bounds );
		for ( int i = 0; i < 3; i++ ) point[i] = Coordinate();
		radius = Radius();

		verbose = from >= 0 && q >= from && q < from + 100;
		if ( verbose ) {
			printf( "q%d planes %d nocull %d b %g %g %g %g %g %g pt %g %g %g r %g org %g %g %g:", q, numPlanes, noCull.integer,
				bounds[0][0], bounds[0][1], bounds[0][2], bounds[1][0], bounds[1][1], bounds[1][2],
				point[0], point[1], point[2], radius, tr.or.origin[0], tr.or.origin[1], tr.or.origin[2] );
		}
		Take( 0, R_CullBox( bounds ) );
		Take( 0, R_CullLocalBox( bounds ) );
		Take( 1, R_CullPointAndRadius( point, radius ) );
		Take( 1, R_CullLocalPointAndRadius( point, radius ) );
		Take( 1, R_CullPointAndRadiusEx( point, radius, planes, 1 + Next() % 5 ) );
		if ( verbose ) printf( "\n" );
		if ( q % 100 == 99 ) {
			printf( "%d %016llx\n", q + 1, (unsigned long long)hash );
		}
	}
	for ( int k = 0; k < 2; k++ )
		printf( "%s in %d clip %d out %d\n", k ? "balls" : "boxes", counts[k][0], counts[k][1], counts[k][2] );
	printf( "done\n" );
	return 0;
}
