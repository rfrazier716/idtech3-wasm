/* A library that does nothing, for the negative test: every packet is dropped. */
int idt3_rs_sv_route( const unsigned char *data, int cursize, int maxsize, const void *from,
	const void *seats, int count, int *complaints, int *newPort, int *squeezed ) {
	*complaints = 0; *newPort = -1; *squeezed = 0; return -1;
}
int idt3_rs_sv_question( const char *word, int authorizing ) { return 7; }
