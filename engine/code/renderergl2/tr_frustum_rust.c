/*
 * idtech3-wasm: the planes that bound a view, from rust/render
 * (render::bounding_planes, binder/src/frustum.rs).
 *
 * Replaces R_SetupFrustum in tr_main.c, which the product compiles with
 * IDT3_RUST_FRUSTUM (renderer_gl2.cmake); without it tr_main.c keeps the C as
 * the reference (harness/checks/view-frustum). C copies the planes into the view.
 */
#include "tr_local.h"

int idt3_rs_view_planes( float *normals, float *dists, int *signbits, const float *origin, const float *axis,
	float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep );

void R_SetupFrustum( viewParms_t *dest, float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep ) {
	float	normals[5][3], dists[5];
	int		signbits[5], i, count;

	count = idt3_rs_view_planes( normals[0], dists, signbits, dest->or.origin, dest->or.axis[0],
		xmin, xmax, ymax, zProj, zFar, stereoSep );
	for ( i = 0; i < count; i++ ) {
		VectorCopy( normals[i], dest->frustum[i].normal );
		dest->frustum[i].type = PLANE_NON_AXIAL;
		dest->frustum[i].dist = dists[i];
		dest->frustum[i].signbits = signbits[i];
	}
	if ( count == 5 ) {
		dest->flags |= VPF_FARPLANEFRUSTUM;
	}
}
