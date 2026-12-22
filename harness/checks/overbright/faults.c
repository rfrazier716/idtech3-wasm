/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void __real_idt3_rs_overbright_bytes( const unsigned char *in, unsigned char *out, int shift );
void __real_idt3_rs_overbright_floats( const float *in, float *out, int shift );

void __wrap_idt3_rs_overbright_bytes( const unsigned char *in, unsigned char *out, int shift ) {
	if ( hostFault == 1 ) {	/* saturate to white instead of keeping the hue */
		int c;
		for ( c = 0; c < 3; c++ ) { int v = in[c] << shift; out[c] = v > 255 ? 255 : v; }
		out[3] = in[3];
		return;
	}
	if ( hostFault == 2 ) shift = shift > 0 ? shift - 1 : shift;	/* one bit short */
	__real_idt3_rs_overbright_bytes( in, out, shift );
	if ( hostFault == 3 ) out[3] = 255;			/* alpha not kept */
	if ( hostFault == 4 && shift < 0 ) out[0] ^= 1;		/* negative step differs */
}

void __wrap_idt3_rs_overbright_floats( const float *in, float *out, int shift ) {
	float keep = in[3];
	if ( hostFault == 5 ) { /* normalised by the red channel only */
		float scale = (float)( 1 << shift ) / 255.0f, r = in[0] * scale;
		if ( r > 1 ) { out[0] = 1; out[1] = in[1] * scale / r; out[2] = in[2] * scale / r; out[3] = keep; return; }
	}
	__real_idt3_rs_overbright_floats( in, out, shift );
	if ( hostFault == 6 ) out[3] = 0;			/* alpha not kept */
	if ( hostFault == 7 && in[1] * (float)( 1 << shift ) / 255.0f > 1 ) out[1] *= 0.99f;
}
