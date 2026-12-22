/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_cull_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( int, idt3_rs_cull_model, ( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled ) ) {
	mdvFrame_t	f;
	int			r;

	if ( hostFault == 1 ) scaled = 0;		// scaled models use the ball
	if ( hostFault == 2 ) same = 1;			// the old frame's ball never asked
	if ( hostFault == 3 ) noCull = 0;
	if ( hostFault == 4 ) {					// old frame ignored for the box
		f = *newFrame;
		oldFrame = &f;
	}
	if ( hostFault == 5 ) {					// ball of the old frame ignored
		f = *oldFrame;
		oldFrame = newFrame;
		newFrame = &f;
		same = 1;
	}
	if ( hostFault == 6 && numPlanes == 5 ) numPlanes = 4;
	r = __real_idt3_rs_cull_model( planes, numPlanes, noCull, pose, newFrame, oldFrame, same, scaled );
	if ( hostFault == 7 && ( r & 3 ) == CULL_CLIP && ( r >> 2 ) == 1 ) r = CULL_OUT;	// agreed clip, then out
	if ( hostFault == 8 && ( r >> 2 ) == 1 ) r &= 3;		// counter of an agreed clip lost
	return r;
}
