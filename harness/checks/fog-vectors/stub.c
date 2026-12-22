/* A library that writes zeros, for the negative test. */
#include <string.h>
void idt3_rs_fog_values( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	float *distance, float *depth, float *eyeT ) {
	memset( distance, 0, 4 * sizeof( float ) );
	if ( plane ) memset( depth, 0, 4 * sizeof( float ) );
	*eyeT = 0;
}
