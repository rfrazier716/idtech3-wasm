/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <stdlib.h>
#include <string.h>
#include <ctype.h>

extern int	hostFault;

void __real_idt3_rs_md5_hex( const unsigned char *prefix, int prefix_length, const unsigned char *data, int data_length, unsigned char *out );

void __wrap_idt3_rs_md5_hex( const unsigned char *prefix, int prefix_length, const unsigned char *data, int data_length, unsigned char *out ) {
	if ( hostFault == 1 ) prefix_length = 0;	// prefix ignored
	if ( hostFault == 3 && data_length > 1 ) data_length--;	// last byte lost
	if ( hostFault == 4 && prefix_length > 0 ) {	// prefix after the data
		unsigned char *copy = malloc( data_length + prefix_length );
		memcpy( copy, data, data_length );
		memcpy( copy + data_length, prefix, prefix_length );
		__real_idt3_rs_md5_hex( copy, 0, copy, data_length + prefix_length, out );
		free( copy );
		return;
	}
	__real_idt3_rs_md5_hex( prefix, prefix_length, data, data_length, out );
	if ( hostFault == 2 ) for ( int i = 0; i < 32; i++ ) out[i] = tolower( out[i] );	// lower case digits
	if ( hostFault == 5 && ( data_length + prefix_length ) % 64 >= 56 ) out[31] ^= 1;	// length not given its own block
}
