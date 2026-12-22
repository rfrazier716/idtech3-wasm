/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderercommon/tr_common.h"
#include "renderercommon/tr_image_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

static idt3_found_t	last;

WRAP( uint32_t, idt3_rs_image_open, ( uint32_t format, const byte *file, size_t length, idt3_found_t *found ) ) {
	const uint32_t	refusal = __real_idt3_rs_image_open( format, file, length, found );
	uint32_t		side;

	last = *found;
	switch ( hostFault ) {
	case 1: if ( refusal == IDT3_CODING ) return IDT3_ARRANGEMENT; break;
	case 2: if ( refusal == IDT3_NO_HEADER ) return IDT3_CODING; break;
	case 3: found->detail = 0; break;
	case 4: side = found->width; found->width = found->height; found->height = side; last = *found; break;
	}
	return refusal;
}

WRAP( uint32_t, idt3_rs_image_decode, ( uint32_t format, const byte *file, size_t length, byte *rgba ) ) {
	const uint32_t	refusal = __real_idt3_rs_image_decode( format, file, length, rgba );
	const size_t	size = (size_t)last.width * last.height * 4;
	size_t			i;

	if ( refusal ) {
		return hostFault == 5 ? 0 : refusal;
	}
	if ( hostFault == 6 ) return IDT3_SIZE;
	for ( i = 0; i < size; i += 4 ) {
		const byte	red = rgba[i];

		if ( hostFault == 7 ) { rgba[i] = rgba[i + 2]; rgba[i + 2] = red; }
		if ( hostFault == 8 && rgba[i + 3] == 15 ) rgba[i + 3] = 255;
		if ( hostFault == 9 && rgba[i + 3] == 0 ) rgba[i + 3] = 255;
		if ( hostFault == 10 && rgba[i] == 0xa5 ) rgba[i] = 0;
	}
	if ( hostFault == 11 && size ) rgba[size - 4] ^= 1;
	return refusal;
}
