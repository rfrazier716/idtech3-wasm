/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

int __real_idt3_rs_model_detail( int levels, float scale, int bias, const float *bounds, const float *at,
	const float *eye, const float *forward, const float *projection );

int __wrap_idt3_rs_model_detail( int levels, float scale, int bias, const float *bounds, const float *at,
		const float *eye, const float *forward, const float *projection ) {
	float b[6], p[3], e[3] = { 0, 0, 0 }, f[3], m[16];
	int i, r;

	if ( bounds ) memcpy( b, bounds, sizeof( b ) );
	memcpy( p, at, sizeof( p ) );
	memcpy( f, forward, sizeof( f ) );
	memcpy( m, projection, sizeof( m ) );
	if ( hostFault == 1 ) bias = 0;					// r_lodbias ignored
	if ( hostFault == 2 ) scale *= 0.5f;			// r_lodscale halved
	if ( hostFault == 3 ) eye = e;					// view from the origin
	if ( hostFault == 4 ) for ( i = 0; i < 3; i++ ) f[i] = -f[i];		// looking backwards
	if ( hostFault == 5 ) for ( i = 0; i < 4; i++ ) { float t = m[ i * 4 + 1 ]; m[ i * 4 + 1 ] = m[ 4 + i ]; m[ 4 + i ] = t; }	// matrix transposed
	if ( hostFault == 6 && bounds ) b[0] = b[1] = b[2] = 0;		// mins ignored
	if ( hostFault == 7 && levels > 1 ) levels--;	// one level lost
	if ( hostFault == 8 ) for ( i = 0; i < 3; i++ ) p[i] += f[i];		// one unit farther
	if ( hostFault == 9 && bounds ) for ( i = 0; i < 6; i++ ) b[i] *= 1.01f;	// ball 1% larger
	r = __real_idt3_rs_model_detail( levels, scale, bias, bounds ? b : NULL, p, eye, f, m );
	if ( hostFault == 10 && levels > 1 && r < levels - 1 ) r++;		// one level coarser
	if ( hostFault == 11 && levels > 1 ) r = levels - 1 - r;		// order reversed
	return r;
}
