/* A library that does nothing, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_marks_rust.h"

static int something;

idt3_marks_t *idt3_rs_marks_new( const void *map, size_t length ) { return (idt3_marks_t *)&something; }
void idt3_rs_marks_free( idt3_marks_t *marks ) {}
void idt3_rs_marks_add( idt3_marks_t *marks, uint32_t number, const idt3_mark_surface_t *surface ) {}
uint32_t idt3_rs_marks_project( idt3_marks_t *marks, const idt3_mark_query_t *query,
		float (*points)[3], markFragment_t *fragments ) { return 0; }
