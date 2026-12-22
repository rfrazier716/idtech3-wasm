/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_world_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

static idt3_sight_drawn_t	spoiled[1 << 16];

WRAP( idt3_sight_t *, idt3_rs_sight_new, ( const idt3_sight_layout_t *layout ) ) {
	idt3_sight_layout_t		l = *layout;
	idt3_sight_surface_t	*surfaces = NULL;
	idt3_sight_leaf_t		*leaves = NULL;
	idt3_sight_t			*sight;

	if ( hostFault == 1 || hostFault == 2 ) {		// every surface is a ball, or has no plane
		surfaces = malloc( sizeof( *surfaces ) * l.numSurfaces + 1 );
		memcpy( surfaces, layout->surfaces, sizeof( *surfaces ) * l.numSurfaces );
		for ( uint32_t i = 0; i < l.numSurfaces; i++ ) {
			if ( hostFault == 1 && surfaces[i].reach & IDT3_SIGHT_BOX ) surfaces[i].reach = IDT3_SIGHT_BALL;
			if ( hostFault == 2 ) surfaces[i].reach &= ~IDT3_SIGHT_PLANE;
		}
		l.surfaces = surfaces;
	}
	if ( hostFault == 3 ) {		// one cluster off
		leaves = malloc( sizeof( *leaves ) * l.numLeaves + 1 );
		memcpy( leaves, layout->leaves, sizeof( *leaves ) * l.numLeaves );
		for ( uint32_t i = 0; i < l.numLeaves; i++ ) {
			if ( leaves[i].cluster > 0 ) leaves[i].cluster--;
		}
		l.leaves = leaves;
	}
	if ( hostFault == 4 ) l.vis = NULL;		// everything in sight
	if ( hostFault == 5 && l.worldSurfaces > 1 ) l.worldSurfaces--;
	sight = __real_idt3_rs_sight_new( &l );
	free( surfaces );
	free( leaves );
	return sight;
}

WRAP( void, idt3_rs_sight_select, ( idt3_sight_t *sight, const idt3_sight_view_t *view,
		idt3_sight_selection_t *selection ) ) {
	idt3_sight_view_t	v = *view;

	if ( hostFault == 6 ) v.flags &= ~IDT3_SIGHT_AREAS_CHANGED;		// a door opens into nothing
	if ( hostFault == 7 ) v.flags &= ~IDT3_SIGHT_FAR_PLANE;
	if ( hostFault == 8 ) v.flags &= ~IDT3_SIGHT_LOCK_PVS;
	if ( hostFault == 9 ) v.flags &= ~IDT3_SIGHT_FACE_CULL;
	if ( hostFault == 10 ) v.flags &= ~IDT3_SIGHT_ORTHOGRAPHIC;
	if ( hostFault == 11 && v.purpose == IDT3_SIGHT_DEPTH ) v.purpose = IDT3_SIGHT_LAMP_SHADOW;
	if ( hostFault == 12 && v.purpose == IDT3_SIGHT_LAMP_SHADOW ) v.purpose = IDT3_SIGHT_PICTURE;
	if ( hostFault == 13 && v.numShades ) v.numShades--;
	if ( hostFault == 14 ) memset( v.closedAreas, 0, sizeof( v.closedAreas ) );
	if ( hostFault == 15 ) v.flags &= ~IDT3_SIGHT_NO_CURVES;
	if ( hostFault == 16 ) v.flags &= ~IDT3_SIGHT_SHOW_CLUSTER_CHANGED;
	if ( hostFault == 17 ) VectorCopy( v.eye, v.pvsOrigin );
	__real_idt3_rs_sight_select( sight, &v, selection );

	if ( hostFault == 18 ) selection->darkGlows = 0;
	if ( hostFault == 19 && selection->leaves ) selection->leaves--;
	if ( hostFault == 20 ) selection->bounds[1][2] += 1;
	if ( hostFault == 21 ) selection->numBeyond = 0;
	if ( hostFault == 22 && selection->note == IDT3_SIGHT_NOTE_BACK ) selection->noteSet = ( selection->noteSet + 1 ) % 5;
	if ( hostFault == 23 ) selection->showClusterTaken = 0;
	if ( hostFault >= 24 && hostFault <= 26 && selection->numDrawn ) {
		memcpy( spoiled, selection->drawn, sizeof( *spoiled ) * selection->numDrawn );
		if ( hostFault == 24 ) selection->numDrawn--;		// one surface fewer
		if ( hostFault == 25 ) {		// a light that reached nothing reaches one
			spoiled[0].glows |= 1u << 31;
		}
		if ( hostFault == 26 ) {		// in another order
			const idt3_sight_drawn_t first = spoiled[0];

			spoiled[0] = spoiled[selection->numDrawn - 1];
			spoiled[selection->numDrawn - 1] = first;
		}
		selection->drawn = spoiled;
	}
}
