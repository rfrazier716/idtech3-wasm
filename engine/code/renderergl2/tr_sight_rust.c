/*
 * idtech3-wasm: inPVS on top of rust/render, in place of R_inPVS in
 * tr_world.c. The rows of visibility still come from collision
 * (CM_ClusterPVS), as they did.
 */
#include "tr_local.h"
#include "tr_sight_rust.h"

// Of the last map loaded. Not on the hunk, so clearing that does no harm.
static idt3_sight_t *s_sight;

void R_LoadSight( const void *map, long length ) {
	// Also what a map left behind whose loading ended in an error
	if ( s_sight ) {
		idt3_rs_sight_free( s_sight );
	}
	s_sight = idt3_rs_sight_new( map, length );
	if ( !s_sight ) {
		ri.Printf( PRINT_WARNING, "WARNING: %s is damaged, inPVS will see nothing\n", tr.world->name );
	}
}

qboolean R_SightInPVS( const vec3_t p1, const vec3_t p2 ) {
	if ( !tr.world ) {
		ri.Error( ERR_DROP, "R_PointInLeaf: bad model" );
	}
	if ( !s_sight ) {
		return qfalse;
	}
	return idt3_rs_sight_sees( s_sight, ri.CM_ClusterPVS( idt3_rs_sight_cluster( s_sight, p1 ) ), p2 ) ? qtrue : qfalse;
}
