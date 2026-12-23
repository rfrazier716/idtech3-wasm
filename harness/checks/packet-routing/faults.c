/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <ctype.h>
extern int hostFault;
int __real_idt3_rs_sv_route( const unsigned char *data, int cursize, int maxsize, const void *from,
	const void *seats, int count, int *complaints, int *newPort, int *squeezed );
int __real_idt3_rs_sv_question( const char *word, int authorizing );

int __wrap_idt3_rs_sv_route( const unsigned char *data, int cursize, int maxsize, const void *from,
	const void *seats, int count, int *complaints, int *newPort, int *squeezed ) {
	int seat;
	if ( hostFault == 1 && cursize > 6 ) cursize = 6;	// the squeeze test bounded by the packet
	seat = __real_idt3_rs_sv_route( data, cursize, hostFault == 1 ? cursize : maxsize, from, seats,
		hostFault == 2 && count > 1 ? count - 1 : count, complaints, newPort, squeezed );	// 2: last seat unseen
	if ( hostFault == 3 ) *newPort = -1;	// the translated port is not taken
	if ( hostFault == 4 ) *complaints = 0;	// no complaints
	if ( hostFault == 5 && seat == -1 && cursize >= 4 && data[0] == 0xff && data[1] == 0xff && data[2] == 0xff ) seat = -2;	// three marker bytes are enough
	return seat;
}

int __wrap_idt3_rs_sv_question( const char *word, int authorizing ) {
	const char *p;
	if ( hostFault == 6 ) for ( p = word; *p; p++ ) if ( isupper( (unsigned char)*p ) && p != word + 2 ) return 7;	// case matters
	return __real_idt3_rs_sv_question( word, hostFault == 7 ? 0 : authorizing );	// 7: ipAuthorize unknown
}
