/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_picture_axes( float *s, float *t, const float *a, const float *b, const float *c,
	const float *ua, const float *ub, const float *uc );
float __real_idt3_rs_vertex_frame( float *tangent, float *bitangent, const float *normal, const float *s, const float *t );

void __wrap_idt3_rs_picture_axes( float *s, float *t, const float *a, const float *b, const float *c,
		const float *ua, const float *ub, const float *uc ) {
	float tmp[3];
	if ( hostFault == 1 ) { const float *x = ub; ub = uc; uc = x; }					// two corners of the picture swapped
	if ( hostFault == 2 ) { const float *x = b; b = c; c = x; }						// two corners of the triangle swapped
	__real_idt3_rs_picture_axes( s, t, a, b, c, ua, ub, uc );
	if ( hostFault == 3 ) { memcpy( tmp, s, 12 ); memcpy( s, t, 12 ); memcpy( t, tmp, 12 ); }	// axes exchanged
	if ( hostFault == 4 ) t[2] = -t[2];												// z of t mirrored
	if ( hostFault == 5 && ( s[0] == 0 && s[1] == 0 && s[2] == 0 ) ) s[0] = 1;		// no area gets a direction
	if ( hostFault == 6 ) { s[1] *= 1.0001f; }										// one part 0.01% off
}

float __wrap_idt3_rs_vertex_frame( float *tangent, float *bitangent, const float *normal, const float *s, const float *t ) {
	float n[3], r;
	memcpy( n, normal, 12 );
	if ( hostFault == 7 ) { n[0] = -n[0]; n[1] = -n[1]; n[2] = -n[2]; }				// normal reversed
	r = __real_idt3_rs_vertex_frame( tangent, bitangent, n, s, t );
	if ( hostFault == 8 ) r = -r;													// handedness reversed
	if ( hostFault == 9 && r < 0 ) r = 1;											// mirror never found
	if ( hostFault == 10 && bitangent ) { bitangent[0] = -bitangent[0]; }			// bitangent x flipped
	if ( hostFault == 11 ) { float x = tangent[0]; tangent[0] = tangent[1]; tangent[1] = x; }	// parts swapped
	if ( hostFault == 12 && bitangent ) { float l = bitangent[0]; bitangent[0] = bitangent[1]; bitangent[1] = l; }
	return r;
}
