/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_fog_values( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	float *distance, float *depth, float *eyeT );

void __wrap_idt3_rs_fog_values( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	float *distance, float *depth, float *eyeT ) {
	float m[16], a[9], pl[4];

	memcpy( m, model, sizeof( m ) );
	memcpy( a, axes, sizeof( a ) );
	if ( plane ) memcpy( pl, plane, sizeof( pl ) );
	if ( hostFault == 1 ) m[6] = m[2];								// wrong matrix entry
	if ( hostFault == 2 ) { float t = a[1]; a[1] = a[3]; a[3] = t; }	// axes partly transposed
	if ( hostFault == 3 && plane ) pl[3] = -pl[3];					// plane distance sign
	if ( hostFault == 4 ) scale = 1;								// scale ignored
	__real_idt3_rs_fog_values( m, origin, a, eye, viewOrigin, viewForward, scale, plane ? pl : 0, distance, depth, eyeT );
	if ( hostFault == 5 ) distance[3] = -distance[3];				// camera offset sign
	if ( hostFault == 6 && plane ) depth[3] += 1e-4f;				// slightly off
	if ( hostFault == 7 ) *eyeT = plane ? -*eyeT : 0;				// eye depth of a surfaceless fog
	if ( hostFault == 8 && !plane ) depth[0] = 0;					// writes depth when it should not
	if ( hostFault == 9 ) distance[2] = -distance[2];				// sign of a z entry
}
