/*
 * Entity culling, C arm: asks the renderer's R_CullBox, R_CullLocalBox,
 * R_CullPointAndRadius(Ex) and R_CullLocalPointAndRadius (the C code of
 * tr_main.c, IDT3_C_CULL) about many random views, boxes and balls, and
 * prints the five answers of every query. The Rust arm is drive.rs,
 * calling rust/render natively (E5 re-root) with the same case
 * generation; check.py compares the lines.
 *
 * usage: driver FAULT QUERIES (fault is for the Rust arm; ignored here)
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_main.c"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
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

static int		counts[2][3];

static int Take( int kind, int answer ) {
	counts[kind][answer]++;
	return answer;
}

int main( int argc, char **argv ) {
	static cvar_t	noCull;
	int				queries = argc > 2 ? atoi( argv[2] ) : 200000;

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

		{
			int a0 = Take( 0, R_CullBox( bounds ) );
			int a1 = Take( 0, R_CullLocalBox( bounds ) );
			int a2 = Take( 1, R_CullPointAndRadius( point, radius ) );
			int a3 = Take( 1, R_CullLocalPointAndRadius( point, radius ) );
			int a4 = Take( 1, R_CullPointAndRadiusEx( point, radius, planes, 1 + Next() % 5 ) );

			printf( "%d %d %d %d %d %d\n", q, a0, a1, a2, a3, a4 );
		}
	}
	for ( int k = 0; k < 2; k++ )
		printf( "%s in %d clip %d out %d\n", k ? "balls" : "boxes", counts[k][0], counts[k][1], counts[k][2] );
	printf( "done\n" );
	return 0;
}
