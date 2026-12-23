/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
#include <stdio.h>
extern int hostFault;
void __real_idt3_rs_sv_ban_listing( const int *kinds, const int *subnets, const char *addresses, int stride, int count, char *out, int cap );

void __wrap_idt3_rs_sv_ban_listing( const int *kinds, const int *subnets, const char *addresses, int stride, int count, char *out, int cap ) {
	static int k[1024];
	char *p;
	int i;
	if ( hostFault == 1 ) { for ( i = 0; i < count; i++ ) k[i] = !kinds[i]; kinds = k; }	// kinds swapped
	if ( hostFault == 6 ) count = count > 1000 ? 1000 : count;	// a shorter list
	__real_idt3_rs_sv_ban_listing( kinds, subnets, addresses, stride, count, out, cap );
	if ( hostFault == 2 && ( p = strstr( out, "Except" ) ) ) {	// exceptions first
		char *q = strstr( out, "Ban #" );
		if ( q && q < p ) { static char t[1 << 17]; strcpy( t, p ); strcat( t, "" ); strncat( t, out, p - out ); strcpy( out, t ); }
	}
	if ( hostFault == 3 && ( p = strstr( out, "#" ) ) ) p[1] = p[1] == '1' ? '0' : p[1];	// the first counted from 0
	if ( hostFault == 4 && ( p = strchr( out, '/' ) ) ) *p = ':';	// a colon for the slash
	if ( hostFault == 5 && ( p = strstr( out, "Ban #" ) ) ) memcpy( p, "ban #", 5 );	// the label's case
}
