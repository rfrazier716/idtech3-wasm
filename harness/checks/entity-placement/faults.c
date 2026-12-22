/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_entity_seat( const float *origin, const float *axes, int scaled, const float *worldToEye,
	const float *eye, float *toEye, float *toWorld, float *viewer );

void __wrap_idt3_rs_entity_seat( const float *origin, const float *axes, int scaled, const float *worldToEye,
		const float *eye, float *toEye, float *toWorld, float *viewer ) {
	float a[9], w[16], p[3], e[3];
	int i;

	memcpy( a, axes, sizeof( a ) );
	memcpy( w, worldToEye, sizeof( w ) );
	memcpy( p, origin, sizeof( p ) );
	memcpy( e, eye, sizeof( e ) );
	if ( hostFault == 1 ) scaled = !scaled;							// scale judged the wrong way
	if ( hostFault == 2 ) { float t = a[1]; a[1] = a[3]; a[3] = t; }	// axes partly transposed
	if ( hostFault == 3 ) { float t = w[1]; w[1] = w[4]; w[4] = t; }	// view matrix partly transposed
	if ( hostFault == 4 ) for ( i = 0; i < 3; i++ ) p[i] = 0;		// origin ignored
	if ( hostFault == 5 ) for ( i = 0; i < 3; i++ ) e[i] = 0;		// viewer taken at the origin
	__real_idt3_rs_entity_seat( p, a, scaled, w, e, toEye, toWorld, viewer );
	if ( hostFault == 6 ) toEye[15] = 0;								// last element lost
	if ( hostFault == 7 ) toWorld[13] = -toWorld[13];				// y of the position flipped
	if ( hostFault == 8 ) viewer[2] = viewer[1];						// z of the viewer wrong
	if ( hostFault == 9 ) toEye[12] += 1e-4f * ( toEye[12] != 0 ? toEye[12] : 1 );	// slightly off
	if ( hostFault == 10 ) toWorld[3] = 1;							// bottom row spoiled
}
