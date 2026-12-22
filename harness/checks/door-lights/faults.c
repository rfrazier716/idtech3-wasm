/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <stdint.h>
#include <string.h>
#include "renderergl2/tr_local.h"

extern int	hostFault;

void __real_idt3_rs_lights_place( dlight_t *lamps, int numLamps, const float *origin, const float *axis );
uint32_t __real_idt3_rs_lights_near_box( dlight_t *lamps, int numLamps, const float *origin, const float *axis,
	const float *bounds );

void __wrap_idt3_rs_lights_place( dlight_t *lamps, int numLamps, const float *origin, const float *axis ) {
	float t[9];
	int i;
	memcpy( t, axis, sizeof( t ) );
	if ( hostFault == 1 ) return;													// places not written
	if ( hostFault == 2 ) { for ( i = 0; i < 9; i++ ) t[i] = axis[( i % 3 ) * 3 + i / 3]; }	// axes transposed
	if ( hostFault == 3 ) origin = vec3_origin;										// body's origin ignored
	__real_idt3_rs_lights_place( lamps, numLamps, origin, t );
}

uint32_t __wrap_idt3_rs_lights_near_box( dlight_t *lamps, int numLamps, const float *origin, const float *axis,
		const float *bounds ) {
	float b[6];
	uint32_t mask;
	int i;
	memcpy( b, bounds, sizeof( b ) );
	if ( hostFault == 4 ) { for ( i = 0; i < 3; i++ ) { b[i] = bounds[i + 3]; b[i + 3] = bounds[i]; } }	// corners swapped
	if ( hostFault == 5 && numLamps > 0 ) numLamps--;									// last light forgotten
	if ( hostFault == 6 ) for ( i = 0; i < numLamps; i++ ) lamps[i].radius *= 0.99f;	// reach 1% short
	mask = __real_idt3_rs_lights_near_box( lamps, numLamps, origin, axis, b );
	if ( hostFault == 6 ) for ( i = 0; i < numLamps; i++ ) lamps[i].radius /= 0.99f;
	if ( hostFault == 7 ) mask <<= 1;													// bits one light off
	if ( hostFault == 8 && numLamps > 1 ) mask &= ~1u;									// first light dropped
	if ( hostFault == 9 ) lamps[0].transformed[0] += 0.5f;								// one place off
	return mask;
}
