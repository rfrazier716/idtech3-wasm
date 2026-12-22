/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_portal_carry( const float *eye, const float *surface, const float *camera, float *origin, float *axes, float *plane );

void __wrap_idt3_rs_portal_carry( const float *eye, const float *surface, const float *camera, float *origin, float *axes, float *plane ) {
	float e[12], s[12], c[12];

	memcpy( e, eye, sizeof( e ) );
	memcpy( s, surface, sizeof( s ) );
	memcpy( c, camera, sizeof( c ) );
	if ( hostFault == 1 ) { float t = s[0]; s[0] = s[1]; s[1] = t; }		/* surface origin x and y swapped */
	if ( hostFault == 2 ) c[2] = 0;											/* camera height ignored */
	if ( hostFault == 3 ) { float t = c[3]; c[3] = c[6]; c[6] = t; }		/* two camera axes crossed */
	if ( hostFault == 4 ) e[2] = 0;											/* eye height ignored */
	__real_idt3_rs_portal_carry( e, s, c, origin, axes, plane );
	if ( hostFault == 5 ) plane[3] = -plane[3];								/* plane distance sign */
	if ( hostFault == 6 ) axes[8] = -axes[8];								/* up flipped */
	if ( hostFault == 7 ) origin[0] *= 1.0000001f;							/* one step off */
	if ( hostFault == 8 ) plane[0] = -plane[0];								/* plane faces the wrong way */
}
