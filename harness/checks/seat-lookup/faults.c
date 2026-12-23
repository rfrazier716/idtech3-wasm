/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
#include <stdlib.h>
extern int hostFault;
int __real_idt3_rs_sv_player_handle( const char *h, const char *n, const unsigned char *u, int c );
int __real_idt3_rs_sv_player_number( const char *t, const unsigned char *u, int c, int *id );

int __wrap_idt3_rs_sv_player_handle( const char *h, const char *n, const unsigned char *u, int c ) {
	static unsigned char used[64];
	char text[128];
	int i;
	memcpy( used, u, c );
	strncpy( text, h, sizeof( text ) - 1 );
	text[sizeof( text ) - 1] = 0;
	if ( hostFault == 1 && strlen( text ) > 3 ) text[3] = 0;	// names matched by their first three letters
	if ( hostFault == 2 && c ) used[c - 1] = 0;	// last seat unseen
	if ( hostFault == 3 && text[0] == 0 ) return -1;	// empty handle names nobody
	if ( hostFault == 4 ) { int s = __real_idt3_rs_sv_player_handle( text, n, used, c ); if ( s >= 0 ) { for ( i = s + 1; i < c; i++ ) if ( used[i] && !strncmp( n + i * 32, n + s * 32, 32 ) ) return i; } return s; }	// last match, not first
	if ( hostFault == 5 ) { for ( i = 0; text[i]; i++ ) if ( text[i] < '0' || text[i] > '9' ) break; if ( !text[i] ) { int s = atoi( text ); return s >= 0 && s < c && used[s] ? s : -1; } }	// a number that misses is not tried as a name
	return __real_idt3_rs_sv_player_handle( text, n, used, c );
}

int __wrap_idt3_rs_sv_player_number( const char *t, const unsigned char *u, int c, int *id ) {
	int r;
	if ( hostFault == 6 ) c--;	// last seat out of range
	if ( hostFault == 7 && t[0] == '-' ) t++;	// sign accepted
	r = __real_idt3_rs_sv_player_number( t, u, c, id );
	if ( hostFault == 8 && r == -3 ) r = -2;	// empty seat worded as out of range
	if ( hostFault == 9 && r == -2 ) *id = *id + 1;	// wrong number quoted
	return r;
}
