/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

int __real_idt3_rs_pattern_matches( const char *pattern, const char *text, int path );

int __wrap_idt3_rs_pattern_matches( const char *pattern, const char *text, int path ) {
	int r;

	if ( hostFault == 1 ) path = 0;	// paths read like names
	if ( hostFault == 2 ) path = 1;	// names read like paths
	r = __real_idt3_rs_pattern_matches( pattern, text, path );
	if ( hostFault == 3 && strlen( text ) > 60 ) r = !r;	// long texts answer wrongly
	if ( hostFault == 4 && strchr( pattern, '[' ) ) r = 0;	// sets never match
	if ( hostFault == 5 && r && strchr( text, '-' ) ) r = 0;	// dashes in the text
	if ( hostFault == 6 && !*text ) r = 0;	// empty text matches nothing
	return r;
}
