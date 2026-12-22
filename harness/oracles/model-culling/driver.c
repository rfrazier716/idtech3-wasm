/*
 * Asks the renderer's R_CullModel (tr_mesh.c) about many random views, poses,
 * and pairs of frames, and prints a line per hundred answers with the r_speeds
 * counters. Linked once with the C code (IDT3_C_CULL) and once with the Rust
 * one; the lines have to be equal.
 *
 * usage: driver FAULT QUERIES
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_main.c"
#include "renderergl2/tr_mesh.c"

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

static float Radius2( vec3_t b[2] ) {
	vec3_t d;

	VectorSubtract( b[1], b[0], d );
	return VectorLength( d );
}

static uint64_t	hash;
static int		counts[3];

int main( int argc, char **argv ) {
	static cvar_t	noCull;
	int				queries = argc > 2 ? atoi( argv[2] ) : 100000;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	r_nocull = &noCull;
	for ( int q = 0; q < queries; q++ ) {
		cplane_t		planes[5];
		mdvFrame_t		frames[3];
		mdvModel_t		model;
		trRefEntity_t	ent;
		int				numPlanes = Next() % 2 ? 4 : 5, answer;

		for ( int i = 0; i < 5; i++ ) RandomPlane( &planes[i] );
		memcpy( tr.viewParms.frustum, planes, sizeof( planes ) );
		tr.viewParms.flags = numPlanes == 5 ? VPF_FARPLANEFRUSTUM : 0;
		noCull.integer = Next() % 10 == 0;
		RandomPose();
		for ( int f = 0; f < 3; f++ ) {
			vec3_t b[2];

			RandomBounds( b );
			memcpy( frames[f].bounds, b, sizeof( b ) );
			for ( int i = 0; i < 3; i++ ) {
				frames[f].localOrigin[i] = Next() % 3 ? ( b[0][i] + b[1][i] ) / 2 : Coordinate();
				// a ball that holds the box, or one that is too small or too large
			}
			frames[f].radius = Next() % 3 ? Radius() + 0.5f * Radius2( b ) : Radius();
		}
		memset( &model, 0, sizeof( model ) );
		model.frames = frames;
		memset( &ent, 0, sizeof( ent ) );
		ent.e.frame = Next() % 3;
		ent.e.oldframe = Next() % 3 ? ent.e.frame : Next() % 3;
		ent.e.nonNormalizedAxes = Next() % 5 == 0;
		memset( &tr.pc, 0, sizeof( tr.pc ) );
		answer = R_CullModel( &model, &ent );
		counts[answer]++;
		hash = ( hash ^ ( answer + 1 ) ) * 1099511628211ull;
		for ( int i = 0; i < 12; i++ ) hash = ( hash ^ ( ( (int *)&tr.pc )[i] + 7 ) ) * 1099511628211ull;
		if ( q % 100 == 99 ) printf( "%d %016llx\n", q + 1, (unsigned long long)hash );
	}
	printf( "models in %d clip %d out %d\n", counts[0], counts[1], counts[2] );
	printf( "done\n" );
	return 0;
}
