/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

int __real_idt3_rs_flare_sight( const float *point, const float *normal, const float *origin, const float *model,
	const float *projection, const int *viewport, float *out );

int __wrap_idt3_rs_flare_sight( const float *point, const float *normal, const float *origin, const float *model,
	const float *projection, const int *viewport, float *out ) {
	float p[3], o[3], n[3];
	int v[4], r;

	memcpy( p, point, sizeof( p ) );
	memcpy( o, origin, sizeof( o ) );
	if ( normal ) memcpy( n, normal, sizeof( n ) );
	memcpy( v, viewport, sizeof( v ) );
	if ( hostFault == 1 ) p[2] = 0;												/* point height ignored */
	if ( hostFault == 2 ) o[0] = 0;												/* viewer x ignored (fade) */
	if ( hostFault == 3 && normal ) n[1] = -n[1];								/* facing flipped on one axis */
	if ( hostFault == 4 ) v[0] = 0;												/* viewport offset dropped */
	if ( hostFault == 5 ) v[3] = v[2];											/* height taken for width */
	r = __real_idt3_rs_flare_sight( p, normal ? n : 0, o, model, projection, v, out );
	if ( hostFault == 6 && r ) out[2] = -out[2];								/* depth sign */
	if ( hostFault == 7 && r ) out[0] += 1;										/* one pixel off */
	if ( hostFault == 8 && r ) out[3] = 1;										/* no fade */
	return r;
}
