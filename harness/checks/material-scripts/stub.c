/* A library that does nothing, for the negative test. */
#include "renderergl2/tr_shader_rust.h"

static int something;

idt3_materials_t *idt3_rs_materials_new( void ) { return (idt3_materials_t *)&something; }
void idt3_rs_materials_free( idt3_materials_t *materials ) {}
int idt3_rs_materials_add( idt3_materials_t *materials, const char *script, size_t length,
		idt3_script_fault_t *fault ) { return IDT3_SCRIPT_OK; }
void idt3_rs_materials_finish( idt3_materials_t *materials ) {}
const char *idt3_rs_materials_find( const idt3_materials_t *materials, const char *name,
		size_t length ) { return NULL; }
