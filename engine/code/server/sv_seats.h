// idtech3-wasm: which seat an operator's handle or number names is rust/server's
// (server::seats, binder/src/seats.rs). C keeps the clients and prints.
// Returns the seat, or -1 when none is named. names: count records of MAX_NAME_LENGTH bytes.
int idt3_rs_sv_player_handle( const char *handle, const char *names, const unsigned char *used, int count );
// Returns the seat, or -1 not digits, -2 out of range, -3 nobody there (idnum receives the number).
int idt3_rs_sv_player_number( const char *text, const unsigned char *used, int count, int *idnum );
