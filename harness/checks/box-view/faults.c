/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_projection_box( const float *bounds, const float *axis, const float *origin, float *matrix, float *planes );

void __wrap_idt3_rs_projection_box( const float *bounds, const float *axis, const float *origin, float *matrix, float *planes ) {
	float b[6], a[9], o[3];

	memcpy( b, bounds, sizeof( b ) );
	memcpy( a, axis, sizeof( a ) );
	memcpy( o, origin, sizeof( o ) );
	if ( hostFault == 1 ) { float t = b[1]; b[1] = b[2]; b[2] = t; }	/* y and z of the low corner swapped */
	if ( hostFault == 2 ) o[2] = 0;										/* camera height ignored */
	if ( hostFault == 3 ) { a[3] = -a[3]; a[4] = -a[4]; a[5] = -a[5]; }	/* left flipped */
	__real_idt3_rs_projection_box( b, a, o, matrix, planes );
	if ( hostFault == 4 ) planes[19] = planes[15];						/* far distance from the top side */
	if ( hostFault == 5 ) matrix[14] += 0.001f;							/* depth offset slightly off */
	if ( hostFault == 6 ) matrix[13] = -matrix[13];						/* vertical centre sign */
	if ( hostFault == 7 ) planes[3] *= 1.0000001f;						/* one step off */
	if ( hostFault == 8 ) matrix[10] = matrix[10] * 0.5f;				/* depth scale */
}
