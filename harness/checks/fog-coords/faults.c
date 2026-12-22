/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

void __real_idt3_rs_fog_coords( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	const float *xyz, int count, float *st );

void __wrap_idt3_rs_fog_coords( const float *model, const float *origin, const float *axes, const float *eye,
	const float *viewOrigin, const float *viewForward, float scale, const float *plane,
	const float *xyz, int count, float *st ) {
	float m[16], a[9], pl[4];
	int i;

	memcpy( m, model, sizeof( m ) );
	memcpy( a, axes, sizeof( a ) );
	if ( plane ) memcpy( pl, plane, sizeof( pl ) );
	if ( hostFault == 1 ) m[6] = m[2];								// wrong matrix entry
	if ( hostFault == 2 ) { float t = a[1]; a[1] = a[3]; a[3] = t; }	// axes partly transposed
	if ( hostFault == 3 && plane ) pl[3] = -pl[3];					// plane distance sign
	if ( hostFault == 4 ) scale = 1;								// scale ignored
	if ( hostFault == 10 ) count = count > 0 ? count - 1 : 0;		// last point left out
	__real_idt3_rs_fog_coords( m, origin, a, eye, viewOrigin, viewForward, scale, plane ? pl : 0, xyz, count, st );
	for ( i = 0; i < count; i++ ) {
		if ( hostFault == 5 ) st[2 * i] += 1.0f / 512;				// s offset doubled
		if ( hostFault == 6 ) st[2 * i + 1] = st[2 * i + 1] < 0.5f ? st[2 * i + 1] : 30.0f / 32 + 1.0f / 32 * 0; // cut dropped
		if ( hostFault == 7 && st[2 * i + 1] > 0.1f && st[2 * i + 1] < 0.9f ) st[2 * i + 1] += 1e-5f; // slightly off
		if ( hostFault == 8 ) st[2 * i + 1] = ( st[2 * i + 1] == 1.0f / 32 ) ? 0 : st[2 * i + 1];	// outside value
		if ( hostFault == 9 ) { float t = st[2 * i]; st[2 * i] = st[2 * i + 1]; st[2 * i + 1] = t; }	// swapped
	}
}
