// Stands in for renderercommon/tr_common.h (as in harness/checks/noise-field),
// which needs SDL and OpenGL headers. tr_noise.c uses only these.
#include <math.h>
#include <stdlib.h>
#define LERP( a, b, w ) ( ( a ) * ( 1.0f - ( w ) ) + ( b ) * ( w ) )
void R_NoiseInit( void );
float R_NoiseGet4f( float x, float y, float z, double t );
