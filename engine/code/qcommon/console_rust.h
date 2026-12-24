/*
 * idtech3-wasm: the console in Rust (binder/src/console.rs, rust/runtime).
 * Every crossing is listed in binder/seams.toml.
 */
#ifndef CONSOLE_RUST_H
#define CONSOLE_RUST_H

typedef struct idt3_console_s idt3_console_t;

// The comment state of one Cbuf_Execute.
typedef struct {
	unsigned char state[2];
} idt3_cbuf_reading_t;

typedef struct {
	int handle, modificationCount;
	float value;
	int integer;
	char string[256];
} idt3_guest_cvar_t;

idt3_console_t *idt3_rs_console_new( void );
const char *idt3_rs_console_output( idt3_console_t *e );
const char *idt3_rs_console_fault( idt3_console_t *e, int *kind );

void idt3_rs_cvar_init( idt3_console_t *e );
cvar_t *idt3_rs_cvar_get( idt3_console_t *e, const char *name, const char *value, int flags );
cvar_t *idt3_rs_cvar_set( idt3_console_t *e, const char *name, const char *value, int force );
void idt3_rs_cvar_set_safe( idt3_console_t *e, const char *name, const char *value );
cvar_t *idt3_rs_cvar_find( idt3_console_t *e, const char *name );
void idt3_rs_cvar_register( idt3_console_t *e, vmCvar_t *guest, const char *name, const char *value, int flags );
void idt3_rs_cvar_update( idt3_console_t *e, vmCvar_t *guest );
void idt3_rs_cvar_reset_cheats( idt3_console_t *e );
void idt3_rs_cvar_check_range( idt3_console_t *e, const cvar_t *cvar, float min, float max, int integral );
void idt3_rs_cvar_describe( idt3_console_t *e, const cvar_t *cvar, const char *description );
void idt3_rs_cvar_restart( idt3_console_t *e, int unsetGuests );
const char *idt3_rs_cvar_info( idt3_console_t *e, int bit, int big );
const char *idt3_rs_cvar_archive( idt3_console_t *e );
const char *idt3_rs_cvar_name( idt3_console_t *e, int n );
int *idt3_rs_cvar_modified_flags( idt3_console_t *e );

void idt3_rs_cmd_init( idt3_console_t *e );
void idt3_rs_cmd_add( idt3_console_t *e, const char *name, xcommand_t function );
void idt3_rs_cmd_set_completion( idt3_console_t *e, const char *name, completionFunc_t completion );
void idt3_rs_cmd_remove( idt3_console_t *e, const char *name );
void idt3_rs_cmd_remove_guest( idt3_console_t *e, const char *name );
completionFunc_t idt3_rs_cmd_completion( idt3_console_t *e, const char *name );
const char *idt3_rs_cmd_name( idt3_console_t *e, int n );
void idt3_rs_cmd_tokenize( idt3_console_t *e, const char *line, int ignoreQuotes );
int idt3_rs_cmd_argc( idt3_console_t *e );
char *idt3_rs_cmd_argv( idt3_console_t *e, int n );
char *idt3_rs_cmd_args( idt3_console_t *e, int from, int big );
char *idt3_rs_cmd_line( idt3_console_t *e );
void idt3_rs_cmd_sanitize( idt3_console_t *e );
int idt3_rs_cmd_execute( idt3_console_t *e, const char *line, xcommand_t *function,
	const char **file, int *quiet );
void idt3_rs_cmd_exec_file( idt3_console_t *e, const char *file, int quiet, const char *contents );

void idt3_rs_cbuf_add( idt3_console_t *e, const char *text );
void idt3_rs_cbuf_insert( idt3_console_t *e, const char *text );
const char *idt3_rs_cbuf_next( idt3_console_t *e, idt3_cbuf_reading_t *reading );
void idt3_rs_cbuf_note_now( idt3_console_t *e, const char *text );

#endif
