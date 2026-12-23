/* A library that does nothing, for the negative test: every rcon packet is dropped. */
void *idt3_rs_sv_rcon_new( void ) { static int console; return &console; }
int idt3_rs_sv_rcon( void *console, const char *line, const char *offered, const char *password,
	int now, char *command, int size ) { return 0; }
