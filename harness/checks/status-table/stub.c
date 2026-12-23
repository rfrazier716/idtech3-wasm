/* A library that does nothing, for the negative test: the table has no text. */
void idt3_rs_sv_status_head( const char *map, char *out, int cap ) { out[0] = 0; }
void idt3_rs_sv_status_line( int seat, int score, int state, int ping,
		const char *name, const char *address, int rate, char *out, int cap ) { out[0] = 0; }
