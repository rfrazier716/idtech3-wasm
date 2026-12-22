/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_light_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( idt3_light_grid_t *, idt3_rs_light_new, ( const idt3_light_layout_t *layout ) ) {
	idt3_light_layout_t	l = *layout;
	static float		sines[FUNCTABLE_SIZE];

	if ( hostFault == 1 ) l.origin[1] += 1;
	if ( hostFault == 2 ) l.cellsPerUnit[2] *= 2;
	if ( hostFault == 3 ) {		// same number of samples
		l.count[0] = layout->count[1];
		l.count[1] = layout->count[0];
	}
	if ( hostFault == 4 ) l.fineColors = NULL;
	if ( hostFault == 5 ) {		// an exact sine instead of the engine's
		for ( int i = 0; i < FUNCTABLE_SIZE; i++ ) sines[i] = sin( i * 2 * M_PI / FUNCTABLE_SIZE );
		l.sines = sines;
	}
	if ( hostFault == 6 ) {		// one sample in a hundred, unless it is in a wall
		byte *samples = (byte *)l.samples;

		for ( int i = 0; i < l.count[0] * l.count[1] * l.count[2]; i += 100 ) samples[i * 8 + 6]++;
	}
	if ( hostFault == 7 ) return NULL;
	return __real_idt3_rs_light_new( &l );
}

WRAP( void, idt3_rs_light_at, ( const idt3_light_grid_t *grid, const float point[3], idt3_light_t *light ) ) {
	const float beside[3] = { point[0] + ( hostFault == 8 ? 0.25f : 0 ), point[1], point[2] };

	__real_idt3_rs_light_at( grid, beside, light );
	if ( hostFault == 9 ) light->ambient[2] = nextafterf( light->ambient[2], 1000 );
	if ( hostFault == 10 ) light->directed[0] = nextafterf( light->directed[0], 1000 );
	if ( hostFault == 11 ) VectorInverse( light->toward );
}

WRAP( void, idt3_rs_light_toward, ( const idt3_light_grid_t *grid, const float point[3], const float normal[3],
		float toward[3] ) ) {
	__real_idt3_rs_light_toward( grid, point, normal, toward );
	if ( hostFault == 12 ) VectorCopy( normal, toward );
	if ( hostFault == 13 && VectorCompare( normal, toward ) ) {		// never from the front instead
		idt3_light_t light;

		__real_idt3_rs_light_at( grid, point, &light );
		VectorCopy( light.toward, toward );
	}
}

WRAP( void, idt3_rs_light_add_lamps, ( idt3_light_t *light, float least, const float point[3],
		const dlight_t *lamps, uint32_t numLamps ) ) {
	const idt3_light_t before = *light;

	if ( hostFault == 14 ) least = 0;
	if ( hostFault == 15 && numLamps ) numLamps--;
	if ( hostFault == 16 ) numLamps = 0;
	__real_idt3_rs_light_add_lamps( light, least, point, lamps, numLamps );
	if ( hostFault == 17 ) VectorCopy( before.toward, light->toward );
	if ( hostFault == 18 ) {		// each part cut off at 255, not dimmed
		for ( int i = 0; i < 3; i++ ) light->ambient[i] = MIN( before.ambient[i] + least, 255 );
	}
}
