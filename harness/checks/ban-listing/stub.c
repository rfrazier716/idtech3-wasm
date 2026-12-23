/* A library that does nothing, for the negative test: nothing is listed. */
void idt3_rs_sv_ban_listing( const int *kinds, const int *subnets, const char *addresses, int stride, int count, char *out, int cap ) { if ( cap > 0 ) out[0] = 0; }
