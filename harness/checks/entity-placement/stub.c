/* A library that places every entity at the world's origin, for the negative test. */
#include <string.h>
void idt3_rs_entity_seat( const float *origin, const float *axes, int scaled, const float *worldToEye,
	const float *eye, float *toEye, float *toWorld, float *viewer ) {
	memset( toEye, 0, 16 * sizeof( float ) );
	memset( toWorld, 0, 16 * sizeof( float ) );
	memset( viewer, 0, 3 * sizeof( float ) );
}
