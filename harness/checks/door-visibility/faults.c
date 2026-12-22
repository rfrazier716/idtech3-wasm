/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing
   about doors and platforms, to show that the comparison notices. hostFault 0
   changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_world_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

static idt3_sight_drawn_t	spoiled[1 << 16];

WRAP( uint32_t, idt3_rs_sight_doors, ( idt3_sight_t *sight, const idt3_sight_view_t *view,
		const idt3_sight_door_t *door, const uint32_t *surfaces, uint32_t count, uint32_t lit,
		const idt3_sight_drawn_t **drawn ) ) {
	idt3_sight_view_t	v = *view;
	idt3_sight_door_t	d = *door;
	uint32_t			n;

	if ( hostFault == 1 ) VectorCopy( view->eye, d.eye );				// the eye, not in the door's space
	if ( hostFault == 2 ) {												// no turn
		memset( d.axis, 0, sizeof( d.axis ) );
		d.axis[0][0] = d.axis[1][1] = d.axis[2][2] = 1;
	}
	if ( hostFault == 3 ) VectorClear( d.origin );						// no move
	if ( hostFault == 4 ) lit = 1;										// lights asked about always
	if ( hostFault == 5 ) v.flags ^= IDT3_SIGHT_FACE_CULL;
	if ( hostFault == 6 ) v.flags ^= IDT3_SIGHT_FAR_PLANE;
	if ( hostFault == 7 ) v.flags ^= IDT3_SIGHT_NO_CULL;
	if ( hostFault == 8 ) v.flags ^= IDT3_SIGHT_NO_CURVES;
	if ( hostFault == 9 ) v.flags ^= IDT3_SIGHT_ORTHOGRAPHIC;
	if ( hostFault == 10 ) v.purpose = v.purpose == IDT3_SIGHT_PICTURE ? IDT3_SIGHT_DEPTH : IDT3_SIGHT_PICTURE;
	if ( hostFault == 11 && v.numGlows ) v.numGlows--;					// one light fewer

	n = __real_idt3_rs_sight_doors( sight, &v, &d, surfaces, count, lit, drawn );

	if ( hostFault >= 12 && hostFault <= 15 && n ) {
		memcpy( spoiled, *drawn, sizeof( *spoiled ) * n );
		if ( hostFault == 12 ) n--;										// one surface fewer
		if ( hostFault == 13 ) spoiled[0].surface++;				// another surface
		if ( hostFault == 14 ) spoiled[0].glows ^= 1;					// a light
		if ( hostFault == 15 ) {										// in another order
			const idt3_sight_drawn_t first = spoiled[0];

			spoiled[0] = spoiled[n - 1];
			spoiled[n - 1] = first;
		}
		*drawn = spoiled;
	}
	return n;
}
