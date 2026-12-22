/* A library that returns a zero matrix, for the negative test. */
#include <string.h>
void idt3_rs_view_matrix( const float *origin, const float *axes, float *matrix ) {
	memset( matrix, 0, 16 * sizeof( float ) );
}
