/* A library that sees everything, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_cull_rust.h"

int idt3_rs_cull_model( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled ) { return CULL_IN; }
