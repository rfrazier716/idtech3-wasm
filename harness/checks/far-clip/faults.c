/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

float __real_idt3_rs_far_clip( const float *bounds, const float *eye );

float __wrap_idt3_rs_far_clip( const float *bounds, const float *eye ) {
	float b[6], e[3];

	memcpy( b, bounds, sizeof( b ) );
	memcpy( e, eye, sizeof( e ) );
	if ( hostFault == 1 ) { float t = b[0]; b[0] = b[3]; b[3] = t; }	/* x ends swapped: still the same corners... */
	if ( hostFault == 1 ) b[0] = b[3];									/* ...so lose one end instead */
	if ( hostFault == 2 ) e[2] = 0;										/* eye height ignored */
	if ( hostFault == 3 ) b[5] = b[2];									/* high z end lost */
	if ( hostFault == 4 ) e[0] = -e[0];									/* eye sign */
	{
		float r = __real_idt3_rs_far_clip( b, e );
		if ( hostFault == 5 ) r += 0.01f;								/* slightly off */
		if ( hostFault == 6 ) r = r * 1.0000001f;						/* one step off */
		return r;
	}
}
