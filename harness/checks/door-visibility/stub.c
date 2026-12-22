/* A library that sees nothing, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_world_rust.h"

static int something;

idt3_sight_t *idt3_rs_sight_new( const idt3_sight_layout_t *layout ) { return (idt3_sight_t *)&something; }
void idt3_rs_sight_free( idt3_sight_t *sight ) {}
void idt3_rs_sight_select( idt3_sight_t *sight, const idt3_sight_view_t *view, idt3_sight_selection_t *selection ) {
	memset( selection, 0, sizeof( *selection ) );
	VectorSet( selection->bounds[0], 99999, 99999, 99999 );
	VectorSet( selection->bounds[1], -99999, -99999, -99999 );
	selection->darkGlows = ~0u;
}
uint32_t idt3_rs_sight_doors( idt3_sight_t *sight, const idt3_sight_view_t *view, const idt3_sight_door_t *door,
	const uint32_t *surfaces, uint32_t count, uint32_t lit, const idt3_sight_drawn_t **drawn ) { return 0; }
