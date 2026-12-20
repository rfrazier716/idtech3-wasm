/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <ctype.h>
#include <stdlib.h>
#include <string.h>
#include "renderergl2/tr_shader_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

static struct { char *script; size_t length; } held[4096];
static int	numHeld;

WRAP( int, idt3_rs_materials_add, ( idt3_materials_t *materials, const char *script, size_t length,
		idt3_script_fault_t *fault ) ) {
	int status;

	if ( hostFault == 1 && length ) length--;
	if ( hostFault == 2 ) {		// the first script counts, not the last
		idt3_materials_t *scratch = idt3_rs_materials_new();

		status = __real_idt3_rs_materials_add( scratch, script, length, fault );
		idt3_rs_materials_free( scratch );
		if ( status == IDT3_SCRIPT_OK ) {
			held[numHeld].script = memcpy( malloc( length + 1 ), script, length );
			held[numHeld++].length = length;
		}
		return status;
	}
	status = __real_idt3_rs_materials_add( materials, script, length, fault );
	if ( status != IDT3_SCRIPT_OK ) {
		if ( hostFault == 3 ) return IDT3_SCRIPT_OK;
		if ( hostFault == 4 ) return IDT3_SCRIPT_NOT_CLOSED;
		if ( hostFault == 5 ) fault->line++;
		if ( hostFault == 6 ) fault->foundLine++;
		if ( hostFault == 7 ) fault->found = NULL;
		if ( hostFault == 8 ) fault->nameLength--;
		if ( hostFault == 9 ) fault->foundLength--;
	}
	return status;
}

WRAP( void, idt3_rs_materials_finish, ( idt3_materials_t *materials ) ) {
	idt3_script_fault_t fault;

	while ( numHeld ) {
		numHeld--;
		__real_idt3_rs_materials_add( materials, held[numHeld].script, held[numHeld].length, &fault );
	}
	if ( hostFault != 10 ) __real_idt3_rs_materials_finish( materials );
}

WRAP( const char *, idt3_rs_materials_find, ( const idt3_materials_t *materials, const char *name,
		size_t length ) ) {
	const char *text;

	if ( hostFault == 11 && length ) length--;
	if ( hostFault == 12 ) {		// case matters
		for ( size_t i = 0; i < length; i++ ) {
			if ( isupper( (unsigned char)name[i] ) ) return NULL;
		}
	}
	if ( hostFault == 13 && memchr( name, '.', length ) ) {
		length = (const char *)memchr( name, '.', length ) - name;
	}
	text = __real_idt3_rs_materials_find( materials, name, length );
	if ( hostFault == 14 && text && *text ) text++;
	if ( hostFault == 15 && text ) {	// line breaks lost
		char *copy = strdup( text );

		for ( char *c = copy; *c; c++ ) {
			if ( *c == '\n' ) *c = ' ';
		}
		return copy;
	}
	return text;
}
