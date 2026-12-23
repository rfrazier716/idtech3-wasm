/* A library that does nothing, for the negative test: no text, nobody named. */
void idt3_rs_sv_console_line( int kind, const char *words, char *out, int cap ) { out[0] = 0; }
int idt3_rs_sv_sayto_seat( const char *name, const char *names, const unsigned char *used, int count ) { return 0; }
