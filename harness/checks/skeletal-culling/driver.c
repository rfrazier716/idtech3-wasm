/*
 * Skeletal culling, C arm: asks the renderer's MDR and IQM model culls
 * (R_MDRCullModel in tr_animation.c, R_CullIQM in tr_model_iqm.c, the C
 * code under IDT3_C_CULL) about many random views, poses, and pairs of
 * frames, and prints every answer with the twelve r_speeds counters.
 * The Rust arm is drive.rs, calling rust/render natively (E5 re-root)
 * with the same case generation; check.py compares the lines.
 *
 * usage: driver FAULT QUERIES (fault is for the Rust arm; ignored here)
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_main.c"
#include "renderergl2/tr_mesh.c"
#include "renderergl2/tr_animation.c"
#include "renderergl2/tr_model_iqm.c"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				qglesMajorVersion = 3;
cvar_t			*r_nocull;

static uint64_t	state = 0x9e3779b97f4a7c15ull;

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
	if ( Next() % 4 == 0 ) {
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
	if ( Next() % 5 == 0 ) {
		for ( int i = 0; i < 3; i++ )
			for ( int j = 0; j < 3; j++ ) tr.or.axis[i][j] = Range( -2, 2 );
	} else {
		vec3_t angles = { Range( 0, 360 ), Range( 0, 360 ), Range( 0, 360 ) };
		AnglesToAxis( angles, tr.or.axis );
	}
}

static void RandomBounds( float b[2][3] ) {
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

static float Radius2( float b[2][3] ) {
	vec3_t d;

	VectorSubtract( b[1], b[0], d );
	return VectorLength( d );
}

#define FRAMES 3
static int		counts[2][3];

static int Answer( int kind, int answer ) {
	counts[kind][answer]++;
	return answer;
}

static void PrintCounters( void ) {
	for ( int i = 0; i < 12; i++ ) printf( " %d", ( (int *)&tr.pc )[i] );
}

int main( int argc, char **argv ) {
	static cvar_t	noCull;
	static byte		file[sizeof( mdrHeader_t ) + FRAMES * ( sizeof( mdrFrame_t ) + 4 * sizeof( mdrBone_t ) )];
	int				queries = argc > 2 ? atoi( argv[2] ) : 200000;

	r_nocull = &noCull;
	for ( int q = 0; q < queries; q++ ) {
		cplane_t		planes[5];
		mdrHeader_t		*header = (mdrHeader_t *)file;
		iqmData_t		iqm;
		float			iqmBounds[FRAMES * 6];
		trRefEntity_t	ent;
		int				numPlanes = Next() % 2 ? 4 : 5, frameSize;

		for ( int i = 0; i < 5; i++ ) RandomPlane( &planes[i] );
		memcpy( tr.viewParms.frustum, planes, sizeof( planes ) );
		tr.viewParms.flags = numPlanes == 5 ? VPF_FARPLANEFRUSTUM : 0;
		noCull.integer = Next() % 10 == 0;
		RandomPose();

		// An MDR: frames of a bone-dependent size after the header, bones as garbage.
		memset( file, 0xa5, sizeof( file ) );
		memset( header, 0, sizeof( *header ) );
		header->numFrames = FRAMES;
		header->numBones = Next() % 4;
		header->ofsFrames = sizeof( *header ) + 4 * ( Next() % 3 );
		frameSize = (size_t)( &((mdrFrame_t *)0)->bones[ header->numBones ] );
		for ( int f = 0; f < FRAMES; f++ ) {
			mdrFrame_t *frame = (mdrFrame_t *)( file + header->ofsFrames + frameSize * f );
			float b[2][3];

			RandomBounds( b );
			memcpy( frame->bounds, b, sizeof( b ) );
			for ( int i = 0; i < 3; i++ )
				frame->localOrigin[i] = Next() % 3 ? ( b[0][i] + b[1][i] ) / 2 : Coordinate();
			frame->radius = Next() % 3 ? Radius() + 0.5f * Radius2( b ) : Radius();
			// the same boxes for IQM, so both formats see many answers
			memcpy( iqmBounds + 6 * f, b, sizeof( b ) );
		}
		memset( &ent, 0, sizeof( ent ) );
		ent.e.frame = Next() % FRAMES;
		ent.e.oldframe = Next() % 3 ? ent.e.frame : Next() % FRAMES;
		ent.e.nonNormalizedAxes = Next() % 5 == 0;

		memset( &tr.pc, 0, sizeof( tr.pc ) );
		printf( "%d %d", q, Answer( 0, R_MDRCullModel( header, &ent ) ) );
		PrintCounters();

		// An IQM: a box per frame, or none at all.
		memset( &iqm, 0, sizeof( iqm ) );
		iqm.num_frames = FRAMES;
		iqm.bounds = Next() % 20 ? iqmBounds : NULL;
		if ( Next() % 2 ) ent.e.oldframe = Next() % FRAMES;
		memset( &tr.pc, 0, sizeof( tr.pc ) );
		printf( " %d", Answer( 1, R_CullIQM( &iqm, &ent ) ) );
		PrintCounters();
		printf( "\n" );
	}
	printf( "mdr in %d clip %d out %d\n", counts[0][0], counts[0][1], counts[0][2] );
	printf( "iqm in %d clip %d out %d\n", counts[1][0], counts[1][1], counts[1][2] );
	printf( "done\n" );
	return 0;
}
