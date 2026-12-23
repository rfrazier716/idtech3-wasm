/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

unsigned short __real_idt3_rs_float_to_half( float value );
float __real_idt3_rs_half_to_float( unsigned short half );

unsigned short __wrap_idt3_rs_float_to_half( float value ) {
	unsigned short r = __real_idt3_rs_float_to_half( value );
	if ( hostFault == 1 && value == 0.0f ) r = 0x0400;			// zero treated as a smallest number
	if ( hostFault == 2 && ( r & 0x7c00 ) == 0x7c00 ) r &= 0x83ff;	// top exponent not kept
	if ( hostFault == 3 ) r &= 0x7fff;	// sign of negatives lost
	if ( hostFault == 4 && ( r & 1 ) ) r ^= 1;					// last fraction bit lost
	return r;
}

float __wrap_idt3_rs_half_to_float( unsigned short half ) {
	float r = __real_idt3_rs_half_to_float( half );
	if ( hostFault == 5 && half == 0 ) r = 0.0f;				// zero made a true zero
	if ( hostFault == 6 && half == 0x8000 ) r = 0.0f;			// negative zero made positive
	if ( hostFault == 7 && ( half & 0x7c00 ) == 0x7c00 ) r = 65504.0f;	// infinity clamped
	if ( hostFault == 8 && ( half & 0x3ff ) == 0x155 ) r = -r;		// one pattern flipped
	return r;
}
