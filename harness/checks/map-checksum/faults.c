/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <stdlib.h>
#include <string.h>

extern int	hostFault;

unsigned __real_idt3_rs_block_checksum( const void *data, int length );

unsigned __wrap_idt3_rs_block_checksum( const void *data, int length ) {
	const unsigned char *bytes = data;
	static const unsigned char zero = 0;
	unsigned char *copy;
	unsigned r;

	if ( hostFault == 1 ) return __real_idt3_rs_block_checksum( data, length & ~3 );	// bytes after the last word lost
	if ( hostFault == 2 && length > 0 ) return __real_idt3_rs_block_checksum( bytes + 1, length - 1 );	// first byte skipped
	if ( hostFault == 3 && length == 0 ) return __real_idt3_rs_block_checksum( &zero, 1 );	// empty not special
	if ( hostFault == 4 && length >= 4 ) {	// words read big-endian
		copy = malloc( length );
		memcpy( copy, data, length );
		for ( int i = 0; i + 3 < length; i += 4 ) {
			unsigned char t = copy[i]; copy[i] = copy[i + 3]; copy[i + 3] = t;
			t = copy[i + 1]; copy[i + 1] = copy[i + 2]; copy[i + 2] = t;
		}
		r = __real_idt3_rs_block_checksum( copy, length );
		free( copy );
		return r;
	}
	r = __real_idt3_rs_block_checksum( data, length );
	if ( hostFault == 5 && length % 64 >= 56 ) r ^= 1;	// length not given its own block
	return r;
}
