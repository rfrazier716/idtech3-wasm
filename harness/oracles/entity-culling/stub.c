/* A library that sees everything, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_cull_rust.h"

int idt3_rs_cull_box( const cplane_t *planes, int numPlanes, const vec3_t bounds[2] ) { return CULL_IN; }
int idt3_rs_cull_local_box( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t bounds[2] ) { return CULL_IN; }
int idt3_rs_cull_ball( const cplane_t *planes, int numPlanes, int noCull, const vec3_t point, float radius ) {
	return CULL_IN;
}
int idt3_rs_cull_local_ball( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t point, float radius ) { return CULL_IN; }
