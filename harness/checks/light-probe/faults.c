/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <stddef.h>

extern int	hostFault;

int __real_idt3_rs_probe_nearest( const float *first, size_t stride, int count, const float *point, float within );

int __wrap_idt3_rs_probe_nearest( const float *first, size_t stride, int count, const float *point, float within ) {
	float p[3] = { point[0], point[1], point[2] };
	int r;
	if ( hostFault == 2 && count > 0 ) count--;							// last probe forgotten
	if ( hostFault == 3 ) { p[2] = 0.0f; }									// height ignored
	if ( hostFault == 4 ) within *= 4.0f;									// reach too long
	if ( hostFault == 5 ) within *= 0.99f;									// reach 1% short
	if ( hostFault == 6 && stride > 0 ) stride -= 4;						// stride wrong
	r = __real_idt3_rs_probe_nearest( first, stride, count, p, within );
	if ( hostFault == 1 ) return r > 0 ? r - 1 : r;						// counted from 0
	if ( hostFault == 7 && r > 1 ) return r - 1;							// one probe early
	if ( hostFault == 8 && count > 1 ) {									// ties go to the later probe
		int again = __real_idt3_rs_probe_nearest( first + 0, stride, count, p, within );
		(void)again;
		if ( r > 0 && r < count ) {
			const float *a = (const float *)( (const char *)first + (size_t)( r - 1 ) * stride );
			const float *b = (const float *)( (const char *)first + (size_t)r * stride );
			float da = 0, db = 0; int i;
			for ( i = 0; i < 3; i++ ) { da += ( p[i] - a[i] ) * ( p[i] - a[i] ); db += ( p[i] - b[i] ) * ( p[i] - b[i] ); }
			if ( da == db ) return r + 1;
		}
	}
	return r;
}
