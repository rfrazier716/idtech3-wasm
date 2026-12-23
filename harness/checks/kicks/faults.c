/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
extern int	hostFault;

int __real_idt3_rs_sv_kick( int kind, const char *handle, const char *names, const unsigned char *links, int count, unsigned char *drop );

int __wrap_idt3_rs_sv_kick( int kind, const char *handle, const char *names, const unsigned char *links, int count, unsigned char *drop ) {
	unsigned char l[64];
	int told, i;
	if ( hostFault == 1 && kind == 1 ) kind = 2;	// kickall kicks bots only
	if ( hostFault == 2 && kind == 2 ) kind = 1;	// kickbots kicks everyone
	if ( hostFault == 3 && count < 64 ) {	// the host is kickable
		memcpy( l, links, count );
		for ( i = 0; i < count; i++ ) if ( l[i] == 1 ) l[i] = 3;
		links = l;
	}
	if ( hostFault == 4 && count < 64 ) {	// empty seats are kicked as players
		memcpy( l, links, count );
		for ( i = 0; i < count; i++ ) if ( l[i] == 0 ) l[i] = 3;
		links = l;
	}
	if ( hostFault == 5 && kind == 0 && count > 0 ) count--;	// the last seat cannot be named
	told = __real_idt3_rs_sv_kick( kind, handle, names, links, count, drop );
	if ( hostFault == 6 && kind == 0 ) told &= ~1;	// no word for an unknown player
	if ( hostFault == 7 && ( told & 2 ) ) told = 0;	// the host is spared in silence
	if ( hostFault == 8 && kind == 0 && count > 1 ) {	// a sweep word kicks one fewer
		for ( i = count - 1; i >= 0; i-- ) if ( drop[i] && ( told & 1 ) ) { drop[i] = 0; break; }
	}
	return told;
}
