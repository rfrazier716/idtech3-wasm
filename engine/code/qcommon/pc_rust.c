/*
 * idtech3-wasm: shim for the Rust PC script parser. Holds the one shared
 * SourceSet (C shares one handle table across cgame, UI, and game guests),
 * drains queued warnings after each call, and serves file bytes from the
 * VFS. Compiled only under IDT3_RUST_PC (binder feature "rust-pc").
 */
#include "q_shared.h"
#include "qcommon.h"
#include "pc_rust.h"

static idt3_pc_t *pc;

static idt3_pc_t *Pc( void ) {
	if ( !pc ) {
		pc = idt3_rs_pc_new();
	}
	return pc;
}

static void Settle( void ) {
	const char *text;
	while ( ( text = idt3_rs_pc_output( pc ) ) != NULL ) {
		Com_Printf( "%s", text );
	}
}

int idt3_c_pc_read_file( const char *path, void **out_buf ) {
	/* FS_ReadFile raises a fatal error on an empty name, which would
	 * longjmp across the Rust frames that asked. */
	if ( !path || !path[0] ) {
		if ( out_buf ) {
			*out_buf = NULL;
		}
		return -1;
	}
	return FS_ReadFile( path, out_buf );
}

void idt3_c_pc_free_file( void *buf ) {
	FS_FreeFile( buf );
}

int PC_Rust_AddGlobalDefine( char *define ) {
	int ret = idt3_rs_pc_add_global_define( Pc(), define );
	Settle();
	return ret;
}

int PC_Rust_LoadSourceHandle( const char *filename ) {
	int ret = idt3_rs_pc_load_source( Pc(), filename );
	Settle();
	return ret;
}

int PC_Rust_FreeSourceHandle( int handle ) {
	int ret = idt3_rs_pc_free_source( Pc(), handle );
	Settle();
	return ret;
}

int PC_Rust_ReadTokenHandle( int handle, pc_token_t *pc_token ) {
	int ret = idt3_rs_pc_read_token( Pc(), handle, pc_token );
	Settle();
	return ret;
}

int PC_Rust_SourceFileAndLine( int handle, char *filename, int *line ) {
	int ret = idt3_rs_pc_source_file_and_line( Pc(), handle, filename, line );
	Settle();
	return ret;
}

void PC_Rust_RemoveAllGlobalDefines( void ) {
	idt3_rs_pc_remove_all_global_defines( Pc() );
	Settle();
}

void PC_Rust_CheckOpenSourceHandles( void ) {
	idt3_rs_pc_check_open_handles( Pc() );
	Settle();
}
