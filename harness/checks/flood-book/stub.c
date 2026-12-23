/* A library that does nothing, for the negative test: no request is ever refused. */
void *idt3_rs_sv_flood_book_new( void ) { static int book; return &book; }
int idt3_rs_sv_flood_address( void *book, int kind, const unsigned char *ip, const unsigned char *ip6,
	int foundAt, int now, int burst, int period ) { return 0; }
int idt3_rs_sv_flood( int *lastTime, signed char *held, int now, int burst, int period ) { return 0; }
