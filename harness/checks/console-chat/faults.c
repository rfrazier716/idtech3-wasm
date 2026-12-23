/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
extern int	hostFault;

void __real_idt3_rs_sv_console_line( int kind, const char *words, char *out, int cap );
int __real_idt3_rs_sv_sayto_seat( const char *name, const char *names, const unsigned char *used, int count );

void __wrap_idt3_rs_sv_console_line( int kind, const char *words, char *out, int cap ) {
	if ( hostFault == 1 && words[0] == '"' ) words++;	// quote dropped but not the last byte... of a shorter line
	if ( hostFault == 2 && kind == 1 ) kind = 0;	// tell speaks as say
	if ( hostFault == 3 && kind == 2 ) kind = 1;	// sayto speaks as tell
	if ( hostFault == 4 && cap > 60 ) cap = 60;	// line cut
	__real_idt3_rs_sv_console_line( kind, words, out, cap );
}

int __wrap_idt3_rs_sv_sayto_seat( const char *name, const char *names, const unsigned char *used, int count ) {
	unsigned char all[16];
	int seat, i;
	if ( hostFault == 5 && count > 0 ) count--;	// the last seat cannot be named
	if ( hostFault == 6 ) { for ( i = 0; i < count && i < 16; i++ ) all[i] = 1; used = all; }	// empty seats named
	seat = __real_idt3_rs_sv_sayto_seat( name, names, used, count );
	if ( hostFault == 7 && seat > 0 ) seat++;	// off by one
	if ( hostFault == 8 && seat < 0 && count > 0 ) seat = 0;	// no such player becomes the first
	return seat;
}
