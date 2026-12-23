/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int hostFault;

int __real_idt3_rs_sv_flood_address( void *book, int kind, const unsigned char *ip, const unsigned char *ip6,
	int foundAt, int now, int burst, int period );

int __wrap_idt3_rs_sv_flood_address( void *book, int kind, const unsigned char *ip, const unsigned char *ip6,
	int foundAt, int now, int burst, int period ) {
	static const unsigned char zero[16];
	unsigned char v6[16];
	int i;

	if ( hostFault == 1 ) foundAt = now;	/* one clock read for both */
	if ( hostFault == 2 && kind == 5 ) kind = 4;	/* IPv6 filed as IPv4 */
	if ( hostFault == 3 && kind == 2 ) kind = 0;	/* loopback takes no place */
	if ( hostFault == 4 && kind == 4 ) ip = zero;	/* every IPv4 address one bucket */
	if ( hostFault == 5 && kind == 5 ) {	/* last IPv6 byte ignored */
		for ( i = 0; i < 16; i++ ) v6[i] = ip6[i];
		v6[15] = 0;
		ip6 = v6;
	}
	if ( hostFault == 6 ) burst++;	/* one more let through */
	if ( hostFault == 7 && foundAt > 0 ) foundAt = 1;	/* buckets never expire by the newcomer's clock */
	return __real_idt3_rs_sv_flood_address( book, kind, ip, ip6, foundAt, now, burst, period );
}
