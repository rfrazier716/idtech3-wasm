/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
extern int	hostFault;

int __real_idt3_rs_sv_kick( int kind, const char *handle, const char *names, const unsigned char *links, int count, unsigned char *drop );

int __wrap_idt3_rs_sv_kick( int kind, const char *handle, const char *names, const unsigned char *links, int count, unsigned char *drop ) {
	unsigned char l[64];
	char moved[16];
	int told, i;
	if ( hostFault == 1 && count < 64 ) {	// the host is kickable
		memcpy( l, links, count );
		for ( i = 0; i < count; i++ ) if ( l[i] == 1 ) l[i] = 3;
		links = l;
	}
	if ( hostFault == 2 && count < 64 ) {	// bots count as the host
		memcpy( l, links, count );
		for ( i = 0; i < count; i++ ) if ( l[i] == 2 ) l[i] = 1;
		links = l;
	}
	if ( hostFault == 3 && kind == 3 ) kind = 1;	// a number kicks everyone
	if ( hostFault == 4 && kind == 3 ) {	// off by one seat
		snprintf( moved, sizeof( moved ), "%d", atoi( handle ) + 1 );
		handle = moved;
	}
	told = __real_idt3_rs_sv_kick( kind, handle, names, links, count, drop );
	if ( hostFault == 5 && ( told & 2 ) ) told = 0;	// the host is spared in silence
	if ( hostFault == 6 ) told |= 1;	// a found seat reported as unknown
	return told;
}
