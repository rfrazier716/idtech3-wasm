/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void __real_idt3_rs_sv_status_head( const char *map, char *out, int cap );
void __real_idt3_rs_sv_status_line( int seat, int score, int state, int ping,
		const char *name, const char *address, int rate, char *out, int cap );

void __wrap_idt3_rs_sv_status_head( const char *map, char *out, int cap ) {
	if ( hostFault == 1 ) map = "";	// map not named
	__real_idt3_rs_sv_status_head( map, out, cap );
}

void __wrap_idt3_rs_sv_status_line( int seat, int score, int state, int ping,
		const char *name, const char *address, int rate, char *out, int cap ) {
	if ( hostFault == 2 && state == 1 ) state = 2;	// leaving shown as connecting
	if ( hostFault == 3 && state == 3 ) state = 2;	// primed shown as connecting
	if ( hostFault == 4 && name[0] == '^' && name[1] ) name += 2;	// leading color dropped
	if ( hostFault == 5 ) seat++;	// seats counted from one
	if ( hostFault == 6 ) rate = ping;	// rate column wrong
	if ( hostFault == 7 && ping >= 9999 ) ping = 9998;	// cap one lower
	if ( hostFault == 8 && cap > 60 ) cap = 60;	// line cut
	__real_idt3_rs_sv_status_line( seat, score, state, ping, name, address, rate, out, cap );
}
