/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_next_power_of_two( int size );

int __wrap_idt3_rs_next_power_of_two( int size ) {
	int r;
	if ( hostFault == 1 ) size++;								// one too big a start
	r = __real_idt3_rs_next_power_of_two( size );
	if ( hostFault == 2 && size > 1 && ( size & ( size - 1 ) ) == 0 ) r <<= 1;	// exact powers go up
	if ( hostFault == 3 && size < 1 ) r = 0;							// nothing for zero and below
	if ( hostFault == 4 && size > 4096 ) r = 4096;						// clamped to a size
	if ( hostFault == 5 && size > 1 ) r = size;							// not rounded
	if ( hostFault == 6 && size > 1 && ( size & ( size - 1 ) ) != 0 ) r >>= 1;	// rounded down
	return r;
}
