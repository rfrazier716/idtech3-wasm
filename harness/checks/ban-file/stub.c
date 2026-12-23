/* A library that does nothing, for the negative test: no line is read, no line is written. */
typedef struct { int exception, address, address_end, subnet; } idt3_saved_ban_t;
int idt3_rs_sv_ban_file_read( const char *t, int len, idt3_saved_ban_t *out, int cap ) { return 0; }
int idt3_rs_sv_ban_file_subnet( int family, int subnet ) { return subnet; }
void idt3_rs_sv_ban_file_line( int e, const char *a, int s, char *out, int cap ) { if ( cap > 0 ) out[0] = 0; }
