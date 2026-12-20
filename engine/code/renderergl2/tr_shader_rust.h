/*
 * idtech3-wasm: material scripts in rust/render, through binder/src/material.rs.
 * Every function is listed in binder/seams.toml.
 */
#ifndef TR_SHADER_RUST_H
#define TR_SHADER_RUST_H

#include <stddef.h>
#include <stdint.h>

// Scripts while they are added, then the library made from them.
typedef struct idt3_materials_s idt3_materials_t;

typedef enum {
	IDT3_SCRIPT_OK = 0,
	IDT3_SCRIPT_NOT_OPENED = 1,
	IDT3_SCRIPT_NOT_CLOSED = 2
} idt3_script_status_t;

// Why a script was refused. The text is in the script itself, without NULs.
typedef struct {
	const char	*name;			// of the definition
	uint32_t	nameLength;
	uint32_t	line;
	const char	*found;			// instead of the brace, NULL if nothing
	uint32_t	foundLength;
	uint32_t	foundLine;
} idt3_script_fault_t;

#ifdef __wasm__
_Static_assert( sizeof( idt3_script_fault_t ) == 24, "mirrored in material.rs" );
_Static_assert( offsetof( idt3_script_fault_t, foundLine ) == 20, "mirrored in material.rs" );
#endif

idt3_materials_t *idt3_rs_materials_new( void );
void	idt3_rs_materials_free( idt3_materials_t *materials );
int		idt3_rs_materials_add( idt3_materials_t *materials, const char *script, size_t length,
			idt3_script_fault_t *fault );
void	idt3_rs_materials_finish( idt3_materials_t *materials );
// The text behind the name, NUL-terminated, until idt3_rs_materials_free.
const char *idt3_rs_materials_find( const idt3_materials_t *materials, const char *name, size_t length );

#endif
