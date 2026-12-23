/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

int __real_idt3_rs_info_line( const char *info, int *at, char *key, int keyCap, char *value, int valueCap );

int __wrap_idt3_rs_info_line( const char *info, int *at, char *key, int keyCap, char *value, int valueCap ) {
	int kind, n;

	if ( hostFault == 1 ) keyCap = 21;	// long keys cut at the column
	if ( hostFault == 2 ) valueCap = 1000;	// long values cut short
	kind = __real_idt3_rs_info_line( info, at, key, keyCap, value, valueCap );
	n = (int)strlen( key );
	if ( hostFault == 3 && kind == 2 ) kind = 1;	// missing value shown as empty
	if ( hostFault == 4 && kind == 1 && *at > 40 ) kind = 0;	// listing stops early
	if ( hostFault == 5 && n == 20 && key[19] == ' ' ) key[19] = 0;	// column one short
	if ( hostFault == 6 && kind && info[*at] ) ++*at;	// next key loses a letter
	if ( hostFault == 7 && kind == 1 && key[0] == ' ' && n == 20 && key[19] == ' ' && key[1] == ' ' )
		return __wrap_idt3_rs_info_line( info, at, key, keyCap, value, valueCap );	// empty keys skipped
	if ( hostFault == 8 && kind == 1 && n > 20 ) value[0] = 0;	// long keys' values lost
	return kind;
}
