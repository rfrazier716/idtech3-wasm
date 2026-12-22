/* A library that writes zeros, for the negative test. */
#include <string.h>
void idt3_rs_fog_coords( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	const float *xyz, int count, float *st ) {
	memset( st, 0, 2 * count * sizeof( float ) );
}
