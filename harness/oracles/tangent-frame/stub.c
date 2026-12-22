/* A library that finds no direction and no frame, for the negative test. */
#include <string.h>
void idt3_rs_picture_axes( float *s, float *t, const float *a, const float *b, const float *c,
	const float *ua, const float *ub, const float *uc ) { memset( s, 0, 12 ); memset( t, 0, 12 ); }
float idt3_rs_vertex_frame( float *tangent, float *bitangent, const float *normal, const float *s, const float *t ) {
	memset( tangent, 0, 12 ); if ( bitangent ) memset( bitangent, 0, 12 ); return 1; }
