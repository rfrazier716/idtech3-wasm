/*
 * idtech3-wasm: the view's projection matrix, from rust/render
 * (render::set_sides, render::set_depth; binder/src/projection.rs).
 *
 * Replaces R_SetupProjection and R_SetupProjectionZ in tr_main.c, which the
 * product compiles with IDT3_RUST_PROJECTION (renderer_gl2.cmake); without it
 * tr_main.c keeps the C as the reference (harness/checks/view-projection).
 * C keeps the cvars and the trigonometry (libm is not in Rust's world yet).
 */
#include "tr_local.h"

void idt3_rs_projection_sides( float *matrix, float xmax, float ymax, float zProj, float stereo );
void idt3_rs_projection_depth( float *matrix, float zNear, float zFar, const float *portal,
	const float *axis, const float *origin );

void R_SetupFrustum( viewParms_t *dest, float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep );

void R_SetupProjection(viewParms_t *dest, float zProj, float zFar, qboolean computeFrustum)
{
	float	xmin, xmax, ymax;
	float	stereoSep = r_stereoSeparation->value;

	if(stereoSep != 0)
	{
		if(dest->stereoFrame == STEREO_LEFT)
			stereoSep = zProj / stereoSep;
		else if(dest->stereoFrame == STEREO_RIGHT)
			stereoSep = zProj / -stereoSep;
		else
			stereoSep = 0;
	}

	ymax = zProj * tan(dest->fovY * M_PI / 360.0f);
	xmax = zProj * tan(dest->fovX * M_PI / 360.0f);
	xmin = -xmax;

	idt3_rs_projection_sides( dest->projectionMatrix, xmax, ymax, zProj, stereoSep );

	// Now that we have all the data for the projection matrix we can also setup the view frustum.
	if(computeFrustum)
		R_SetupFrustum(dest, xmin, xmax, ymax, zProj, zFar, stereoSep);
}

void R_SetupProjectionZ(viewParms_t *dest)
{
	idt3_rs_projection_depth( dest->projectionMatrix, r_znear->value, dest->zFar,
		dest->isPortal ? &dest->portalPlane.normal[0] : NULL, dest->or.axis[0], dest->or.origin );
}
