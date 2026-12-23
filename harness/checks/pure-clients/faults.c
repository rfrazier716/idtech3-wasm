/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_sv_purity( const char *const *words, int count, int inPaks, int cgame, int ui,
		const char *loaded, int feed, int feedServerId );

int __wrap_idt3_rs_sv_purity( const char *const *words, int count, int inPaks, int cgame, int ui,
		const char *loaded, int feed, int feedServerId ) {
	if ( hostFault == 1 ) feedServerId = -0x7fffffff;	// stale reports judged
	if ( hostFault == 2 ) inPaks = 1;	// game outside a pk3 accepted
	if ( hostFault == 3 ) loaded = "";	// server's pk3 list ignored
	if ( hostFault == 4 ) feed ^= 1;	// wrong feed
	if ( hostFault == 5 && count > 4 ) count--;	// closing count lost
	if ( hostFault == 6 ) { int t = cgame; cgame = ui; ui = t; }	// cgame and ui swapped
	return __real_idt3_rs_sv_purity( words, count, inPaks, cgame, ui, loaded, feed, feedServerId );
}
