/* A library that does nothing, for the negative test: nobody dropped, nothing said. */
int idt3_rs_sv_kick( int kind, const char *handle, const char *names, const unsigned char *links, int count, unsigned char *drop ) {
	int i;
	for ( i = 0; i < count; i++ ) drop[i] = 0;
	return 0;
}
