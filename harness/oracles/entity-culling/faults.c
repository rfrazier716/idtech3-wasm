/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_cull_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( int, idt3_rs_cull_box, ( const cplane_t *planes, int numPlanes, const vec3_t bounds[2] ) ) {
	if ( hostFault == 1 && numPlanes == 5 ) numPlanes = 4;		// far plane ignored
	if ( hostFault == 2 ) {		// box in the middle only
		vec3_t	c = { ( bounds[0][0] + bounds[1][0] ) / 2, ( bounds[0][1] + bounds[1][1] ) / 2,
			( bounds[0][2] + bounds[1][2] ) / 2 }, b[2];
		VectorCopy( c, b[0] );
		VectorCopy( c, b[1] );
		return __real_idt3_rs_cull_box( planes, numPlanes, (const vec3_t *)b );
	}
	{
		int r = __real_idt3_rs_cull_box( planes, numPlanes, bounds );

		if ( hostFault == 3 && r == CULL_CLIP ) r = CULL_IN;		// clipped counts as inside
		if ( hostFault == 4 && r == CULL_OUT && numPlanes == 4 ) r = CULL_CLIP;
		return r;
	}
}

WRAP( int, idt3_rs_cull_local_box, ( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t bounds[2] ) ) {
	idt3_pose_t	p = *pose;

	if ( hostFault == 5 ) noCull = 0;		// r_nocull ignored
	if ( hostFault == 6 ) VectorClear( p.origin );		// origin dropped
	if ( hostFault == 7 ) {		// axes transposed
		for ( int i = 0; i < 3; i++ )
			for ( int j = 0; j < 3; j++ ) p.axis[i][j] = pose->axis[j][i];
	}
	if ( hostFault == 8 ) {		// bounds do not start at 99999
		for ( int i = 0; i < 3; i++ )
			if ( fabsf( pose->origin[i] ) > 99999 ) p.origin[i] = 0;
	}
	return __real_idt3_rs_cull_local_box( planes, numPlanes, noCull, &p, bounds );
}

WRAP( int, idt3_rs_cull_ball, ( const cplane_t *planes, int numPlanes, int noCull, const vec3_t point, float radius ) ) {
	int r;

	if ( hostFault == 9 ) radius = radius * 0.99f;		// ball too small
	if ( hostFault == 10 ) noCull = 0;
	if ( hostFault == 11 && numPlanes == 5 ) numPlanes = 4;
	r = __real_idt3_rs_cull_ball( planes, numPlanes, noCull, point, radius );
	if ( hostFault == 12 && r == CULL_CLIP ) r = CULL_IN;
	if ( hostFault == 13 && r == CULL_OUT ) r = CULL_CLIP;
	return r;
}

WRAP( int, idt3_rs_cull_local_ball, ( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t point, float radius ) ) {
	idt3_pose_t	p = *pose;

	if ( hostFault == 14 ) VectorClear( p.origin );
	if ( hostFault == 15 ) noCull = 0;
	if ( hostFault == 16 ) {		// axes transposed
		for ( int i = 0; i < 3; i++ )
			for ( int j = 0; j < 3; j++ ) p.axis[i][j] = pose->axis[j][i];
	}
	return __real_idt3_rs_cull_local_ball( planes, numPlanes, noCull, &p, point, radius );
}
