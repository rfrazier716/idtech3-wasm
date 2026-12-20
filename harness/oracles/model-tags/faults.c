/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <math.h>

#include "renderergl2/tr_local.h"
#include "renderergl2/tr_model_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( uint32_t, idt3_rs_rigs_add, ( idt3_rigs_t *rigs, const void *file, size_t length ) ) {
	const uint32_t	number = __real_idt3_rs_rigs_add( rigs, file, length );
	const qboolean	mdr = !memcmp( file, "RDM5", 4 );

	if ( hostFault == 1 && number > 1 ) return number - 1;
	if ( hostFault == 2 && mdr ) return 0;
	if ( hostFault == 3 && mdr && ( (const mdrHeader_t *)file )->ofsFrames < 0 ) return 0;
	return number;
}

WRAP( bool, idt3_rs_rig_bounds, ( const idt3_rigs_t *rigs, uint32_t number, float mins[3], float maxs[3] ) ) {
	const bool	found = __real_idt3_rs_rig_bounds( rigs, number, mins, maxs );

	if ( hostFault == 4 ) maxs[2] = nextafterf( maxs[2], 1e9f );
	if ( hostFault == 5 ) VectorCopy( maxs, mins );
	return hostFault == 6 ? false : found;
}

WRAP( bool, idt3_rs_rig_place, ( const idt3_rigs_t *rigs, uint32_t number, const char *tag, int32_t from,
		int32_t to, float part, orientation_t *place ) ) {
	char	name[MAX_QPATH + 1];	// guests may ask for longer names than files have
	bool	found;

	Q_strncpyz( name, tag, sizeof( name ) );
	if ( hostFault == 7 ) Q_strlwr( name );				// any case
	if ( hostFault == 8 ) name[8] = 0;					// only the start of the name
	if ( hostFault == 9 ) to = from;					// no movement
	if ( hostFault == 10 ) part = Com_Clamp( 0, 1, part );
	if ( hostFault == 11 ) part = 1 - part;
	if ( hostFault == 12 && from > 0 ) from--;
	if ( hostFault == 13 && to >= 50 ) to = 0;			// the first instead of the last
	found = __real_idt3_rs_rig_place( rigs, number, name, from, to, part, place );
	if ( !found ) return hostFault == 14;				// says that it was found
	if ( hostFault == 15 ) place->origin[1] = nextafterf( place->origin[1], 1e9f );
	if ( hostFault == 16 ) {							// rows for columns
		vec3_t	axis[3];

		AxisCopy( place->axis, axis );
		for ( int i = 0; i < 9; i++ ) place->axis[i / 3][i % 3] = axis[i % 3][i / 3];
	}
	if ( hostFault == 17 ) VectorScale( place->axis[2], 1.0001f, place->axis[2] );
	return true;
}
