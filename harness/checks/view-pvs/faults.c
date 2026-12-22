/* Faults between cm_rust.c and libidt3_binder.a (--wrap=idt3_rs_cm_sees).
 * Each hostFault number spoils one part of the answer; check.py
 * --negative-test proves every one changes the output. */
#include "host.h"
#include "qcommon/cm_rust.h"

#define WRAP( ret, name, params ) \
	ret __real_##name params; \
	ret __wrap_##name params

static idt3_cm_effort_t effort;

/* What CM_PointLeafnum would answer: ties go to the front, axial fast path. */
static int CollisionCluster( const idt3_cm_world_t *world, const vec3_t p ) {
	idt3_cm_error_t err;
	return idt3_rs_cm_leaf_info( world, idt3_rs_cm_point_leaf( world, p, &effort ), 0, &err );
}

WRAP( int, idt3_rs_cm_sees, ( const idt3_cm_world_t *world, const vec3_t eye, const vec3_t target ) ) {
	int r = __real_idt3_rs_cm_sees( world, eye, target );
	if ( r < 0 ) {
		return hostFault == 5 ? 0 : r; /* fault 5: no error without a map */
	}
	switch ( hostFault ) {
	case 1: /* everything is seen */
		return 1;
	case 2: /* the question asked backwards */
		return __real_idt3_rs_cm_sees( world, target, eye );
	case 3: { /* the collision rule for points on a split */
		int from = CollisionCluster( world, eye ), to = CollisionCluster( world, target );
		const byte *row = idt3_rs_cm_cluster_pvs( world, from );
		return to >= 0 && ( row[to >> 3] & ( 1 << ( to & 7 ) ) ) ? 1 : 0;
	}
	case 4: /* a target outside the map counts as seen */
		return CollisionCluster( world, target ) < 0 ? 1 : r;
	default:
		return r;
	}
}
