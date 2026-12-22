/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void __real_idt3_rs_fog_fade( const float *st, int count, const float *table, int size, unsigned char *colors );

void __wrap_idt3_rs_fog_fade( const float *st, int count, const float *table, int size, unsigned char *colors ) {
	int i;
	float t[256];
	if ( hostFault == 1 ) size = size > 1 ? size - 1 : size;	// table one short
	if ( hostFault == 2 && count > 0 ) count--;					// last color left out
	if ( hostFault == 3 ) {										// table read backwards
		for ( i = 0; i < size; i++ ) t[i] = table[size - 1 - i];
		table = t;
	}
	if ( hostFault == 4 ) {										// density not inverted: keeps the fog
		for ( i = 0; i < size; i++ ) t[i] = 1.0f - table[i];
		table = t;
	}
	__real_idt3_rs_fog_fade( st, count, table, size, colors );
	for ( i = 0; i < count; i++ ) {
		if ( hostFault == 5 ) colors[4 * i + 3] = 0;			// alpha touched
		if ( hostFault == 6 && colors[4 * i] ) colors[4 * i]--;	// rounded differently
		if ( hostFault == 7 ) { unsigned char c = colors[4 * i]; colors[4 * i] = colors[4 * i + 2]; colors[4 * i + 2] = c; } // channels swapped
	}
}
