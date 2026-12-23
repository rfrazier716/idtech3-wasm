/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
typedef struct { int family; unsigned char bytes[16]; int subnet; int exception; } idt3_ban_t;
extern int hostFault;

int __real_idt3_rs_sv_ban_is_banned( const idt3_ban_t *l, int n, const idt3_ban_t *v );
int __real_idt3_rs_sv_ban_judge( const idt3_ban_t *l, int n, const idt3_ban_t *a, int *at, unsigned char *gone );
int __real_idt3_rs_sv_ban_lift( const idt3_ban_t *l, int n, const idt3_ban_t *t, int e, unsigned char *gone );
int __real_idt3_rs_sv_ban_nth( const idt3_ban_t *l, int n, int e, int number );

int __wrap_idt3_rs_sv_ban_is_banned( const idt3_ban_t *l, int n, const idt3_ban_t *v ) {
	idt3_ban_t copy[1024];
	int i;
	memcpy( copy, l, n * sizeof( *l ) );
	for ( i = 0; i < n; i++ ) {
		if ( hostFault == 1 ) copy[i].exception = 0;	// exceptions ignored
		if ( hostFault == 2 && copy[i].subnet > 8 ) copy[i].subnet--;	// subnet one bit short
		if ( hostFault == 3 ) copy[i].exception = !copy[i].exception;	// kinds swapped
	}
	return __real_idt3_rs_sv_ban_is_banned( copy, n, v );
}

int __wrap_idt3_rs_sv_ban_judge( const idt3_ban_t *l, int n, const idt3_ban_t *a, int *at, unsigned char *gone ) {
	idt3_ban_t entry = *a;
	int r;
	if ( hostFault == 4 ) entry.exception = !entry.exception;	// new entry's kind flipped
	r = __real_idt3_rs_sv_ban_judge( l, n, &entry, at, gone );
	if ( hostFault == 5 && r == 0 ) memset( gone, 0, n );	// nothing swept
	if ( hostFault == 6 && r ) r = 3 - r;	// the two refusals swapped
	if ( hostFault == 7 && r ) *at = 0;	// wrong entry named
	return r;
}

int __wrap_idt3_rs_sv_ban_lift( const idt3_ban_t *l, int n, const idt3_ban_t *t, int e, unsigned char *gone ) {
	idt3_ban_t target = *t;
	if ( hostFault == 8 ) e = !e;	// wrong kind lifted
	if ( hostFault == 9 && target.subnet < 32 ) target.subnet++;	// mask one bit long
	return __real_idt3_rs_sv_ban_lift( l, n, &target, e, gone );
}

int __wrap_idt3_rs_sv_ban_nth( const idt3_ban_t *l, int n, int e, int number ) {
	if ( hostFault == 10 ) number++;	// counted from zero
	if ( hostFault == 11 && n ) n--;	// last entry unseen
	return __real_idt3_rs_sv_ban_nth( l, n, e, number );
}
