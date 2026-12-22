/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_view_matrix( const float *origin, const float *axes, float *matrix );

void __wrap_idt3_rs_view_matrix( const float *origin, const float *axes, float *matrix ) {
	float a[9], p[3];

	memcpy( a, axes, sizeof( a ) );
	memcpy( p, origin, sizeof( p ) );
	if ( hostFault == 1 ) { float t = a[1]; a[1] = a[3]; a[3] = t; }	// axes partly transposed
	if ( hostFault == 2 ) p[0] = 0;										// x of the position ignored
	if ( hostFault == 3 ) { float t = a[6]; a[6] = a[7]; a[7] = t; }	// up axis crossed
	__real_idt3_rs_view_matrix( p, a, matrix );
	if ( hostFault == 4 ) matrix[15] = 0;								// last element lost
	if ( hostFault == 5 ) matrix[13] = -matrix[13];						// y of the position flipped
	if ( hostFault == 6 ) matrix[3] = 1;								// bottom row spoiled
	if ( hostFault == 7 ) matrix[12] += 1e-4f * ( matrix[12] != 0 ? matrix[12] : 1 );	// slightly off
	if ( hostFault == 8 ) matrix[0] = -matrix[0];						// sign of a rotation entry
}
