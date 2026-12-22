/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_fog_holding_ball( const float *center, float radius, const float *first, int count, int stride );
int __real_idt3_rs_fog_holding_frame( const float *origin, const float *frame, const float *first, int count, int stride );
int __real_idt3_rs_fog_holding_poly( const float *xyz, int corners, int cornerStride, const float *first, int count, int stride );

int __wrap_idt3_rs_fog_holding_ball( const float *center, float radius, const float *first, int count, int stride ) {
	float c[3] = { center[0], center[1], center[2] };
	if ( hostFault == 1 ) radius *= 1.0001f;							/* ball a step wider */
	if ( hostFault == 2 ) c[2] = 0;									/* height ignored */
	if ( hostFault == 3 && count > 1 ) { first += stride; count--; }	/* first volume skipped */
	if ( hostFault == 4 && count > 0 ) count--;						/* last volume skipped */
	return __real_idt3_rs_fog_holding_ball( c, radius, first, count, stride ) + ( hostFault == 5 );	/* numbered from 2 */
}

int __wrap_idt3_rs_fog_holding_frame( const float *origin, const float *frame, const float *first, int count, int stride ) {
	float f[6] = { frame[0], frame[1], frame[2], frame[3], frame[4], frame[5] };
	if ( hostFault == 6 ) f[3] = f[0];								/* box flattened */
	return __real_idt3_rs_fog_holding_frame( origin, f, first, count, stride );
}

int __wrap_idt3_rs_fog_holding_poly( const float *xyz, int corners, int cornerStride, const float *first, int count, int stride ) {
	if ( hostFault == 7 && corners > 1 ) corners--;					/* last corner left out */
	if ( hostFault == 8 && corners > 1 ) { xyz += cornerStride; corners--; }	/* first corner left out */
	return __real_idt3_rs_fog_holding_poly( xyz, corners, cornerStride, first, count, stride );
}
