/*
 * idtech3-wasm: the PC script parser (rust/script behind binder/src/pc.rs).
 * Under IDT3_RUST_PC the botlib export table points at these wrappers
 * instead of l_precomp.c; guests and trap numbers are unchanged.
 */
#ifndef PC_RUST_H
#define PC_RUST_H

#include "q_shared.h"

typedef struct idt3_pc_s idt3_pc_t;

_Static_assert( sizeof( pc_token_t ) == 1040, "pc_token_t layout is shared with binder/src/pc.rs" );

idt3_pc_t *idt3_rs_pc_new( void );
int idt3_rs_pc_add_global_define( idt3_pc_t *state, const char *define );
int idt3_rs_pc_load_source( idt3_pc_t *state, const char *filename );
int idt3_rs_pc_free_source( idt3_pc_t *state, int handle );
int idt3_rs_pc_read_token( idt3_pc_t *state, int handle, pc_token_t *token );
int idt3_rs_pc_source_file_and_line( idt3_pc_t *state, int handle, char *filename, int *line );
void idt3_rs_pc_remove_all_global_defines( idt3_pc_t *state );
void idt3_rs_pc_check_open_handles( idt3_pc_t *state );
const char *idt3_rs_pc_output( idt3_pc_t *state );

/* Wrappers with the botlib_export signatures. */
int PC_Rust_AddGlobalDefine( char *define );
int PC_Rust_LoadSourceHandle( const char *filename );
int PC_Rust_FreeSourceHandle( int handle );
int PC_Rust_ReadTokenHandle( int handle, pc_token_t *pc_token );
int PC_Rust_SourceFileAndLine( int handle, char *filename, int *line );
void PC_Rust_RemoveAllGlobalDefines( void );
void PC_Rust_CheckOpenSourceHandles( void );

#endif
