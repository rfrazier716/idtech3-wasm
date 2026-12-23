/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
typedef struct { int exception, address, address_end, subnet; } idt3_saved_ban_t;
extern int hostFault;

int __real_idt3_rs_sv_ban_file_read( const char *t, int len, idt3_saved_ban_t *out, int cap );
int __real_idt3_rs_sv_ban_file_subnet( int family, int subnet );
void __real_idt3_rs_sv_ban_file_line( int e, const char *a, int s, char *out, int cap );

int __wrap_idt3_rs_sv_ban_file_read( const char *t, int len, idt3_saved_ban_t *out, int cap ) {
	int i, n;
	if ( hostFault == 1 && len > 0 && t[len - 1] != '\n' ) {	// an unended last line kept
		static char copy[1 << 17];
		memcpy( copy, t, len );
		copy[len] = '\n';
		n = __real_idt3_rs_sv_ban_file_read( copy, len + 1, out, cap );
		for ( i = 0; i < n; i++ ) if ( out[i].address_end >= len ) n = i;
		return n;
	}
	if ( hostFault == 2 ) cap = cap > 1000 ? 1000 : cap;	// a smaller list
	n = __real_idt3_rs_sv_ban_file_read( t, len, out, cap );
	for ( i = 0; i < n; i++ ) {
		if ( hostFault == 3 ) out[i].exception = t[out[i].address - 2] == '1';	// only '1' is an exception
		if ( hostFault == 4 && out[i].subnet < 0 ) out[i].subnet = -out[i].subnet;	// no sign
		if ( hostFault == 5 && i == n - 1 ) n--;	// the last line lost
		if ( hostFault == 6 ) out[i].address--;	// the byte after the kind read as address
	}
	return n;
}

int __wrap_idt3_rs_sv_ban_file_subnet( int family, int subnet ) {
	if ( hostFault == 7 && family == 3 ) family = 2;	// IPv6 repaired as IPv4
	if ( hostFault == 8 && subnet == 0 ) return 0;	// a written 0 kept
	return __real_idt3_rs_sv_ban_file_subnet( family, subnet );
}

void __wrap_idt3_rs_sv_ban_file_line( int e, const char *a, int s, char *out, int cap ) {
	if ( hostFault == 9 ) e = !e;	// kinds swapped on the way out
	__real_idt3_rs_sv_ban_file_line( e, a, s, out, cap );
	if ( hostFault == 10 ) { size_t n = strlen( out ); if ( n && out[n - 1] == '\n' ) out[n - 1] = 0; }	// no newline
}
