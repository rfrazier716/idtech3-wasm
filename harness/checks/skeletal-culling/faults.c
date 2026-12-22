/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_cull_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( int, idt3_rs_cull_model, ( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled ) ) {
	mdvFrame_t	f, g;
	int			r;

	if ( hostFault == 1 ) scaled = 0;		// IQM and scaled MDR ask balls
	if ( hostFault == 2 ) scaled = 1;		// MDR never asks its balls
	if ( hostFault == 3 ) same = 1;			// the old frame's ball never asked
	if ( hostFault == 4 ) noCull = 0;
	if ( hostFault == 5 ) {					// old frame ignored for the box
		f = *newFrame;
		oldFrame = &f;
	}
	if ( hostFault == 6 && numPlanes == 5 ) numPlanes = 4;
	if ( hostFault == 7 ) {					// MDR frame copied without its ball's center
		f = *newFrame; g = *oldFrame;
		VectorClear( f.localOrigin ); VectorClear( g.localOrigin );
		newFrame = &f; oldFrame = &g;
	}
	if ( hostFault == 8 ) {					// MDR frame copied without its radius
		f = *newFrame; g = *oldFrame;
		f.radius = g.radius = 0;
		newFrame = &f; oldFrame = &g;
	}
	if ( hostFault == 9 ) {					// box corners swapped (lower bound lost)
		f = *newFrame; g = *oldFrame;
		VectorCopy( f.bounds[1], f.bounds[0] ); VectorCopy( g.bounds[1], g.bounds[0] );
		newFrame = &f; oldFrame = &g;
	}
	r = __real_idt3_rs_cull_model( planes, numPlanes, noCull, pose, newFrame, oldFrame, same, scaled );
	if ( hostFault == 10 && ( r >> 2 ) == 1 ) r &= 3;		// counter of an agreed clip lost
	if ( hostFault == 11 && ( r >> 2 ) == 2 ) r &= 3;		// box answer counted as a ball's
	return r;
}
