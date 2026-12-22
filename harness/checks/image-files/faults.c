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
	case 1: if ( format == IDT3_TGA && file[2] == 10 ) return IDT3_VARIANT; break;
	case 2: if ( format == IDT3_PNG && !refusal && file[28] ) return IDT3_DAMAGED; break;
	case 3: found->top_down = false; break;
	case 4: found->top_down = !refusal; break;
	case 5: found->detail = 0; break;
	case 6: if ( refusal ) return IDT3_DAMAGED; break;
	case 7: if ( refusal == IDT3_NO_HEADER ) return IDT3_CUT; break;
	case 8: if ( format == IDT3_PNG && refusal == IDT3_SIZE ) return IDT3_DAMAGED; break;
	case 9: side = found->width; found->width = found->height; found->height = side; break;
	}
	return refusal;
}

WRAP( uint32_t, idt3_rs_image_decode, ( uint32_t format, const byte *file, size_t length, byte *rgba ) ) {
	const uint32_t	refusal = __real_idt3_rs_image_decode( format, file, length, rgba );
	const size_t	width = last.width, height = last.height, size = width * height * 4;
	byte			row[4 * 4096];
	size_t			i;

	if ( refusal ) {
		return hostFault == 10 ? 0 : hostFault == 11 ? IDT3_DAMAGED : refusal;
	}
	for ( i = 0; i < size; i += 4 ) {
		const byte	red = rgba[i];

		if ( hostFault == 12 ) { rgba[i] = rgba[i + 2]; rgba[i + 2] = red; }
		// Transparency of each kind of PNG
		if ( hostFault == 13 && format == IDT3_PNG && file[25] == 0 ) rgba[i + 3] = 255;
		if ( hostFault == 14 && format == IDT3_PNG && file[25] == 2 ) rgba[i + 3] = 255;
		if ( hostFault == 15 && format == IDT3_PNG && file[25] == 3 ) rgba[i + 3] = 255;
		if ( hostFault == 16 && format == IDT3_TGA ) rgba[i + 3] = 255;
		// The lowest bit of one color
		if ( hostFault == 17 && format == IDT3_PNG && file[24] == 16 ) rgba[i] ^= 1;
		if ( hostFault == 18 && format == IDT3_BMP ) rgba[i + 1] ^= 1;
		if ( hostFault == 19 && format == IDT3_PCX ) rgba[i + 2] ^= 1;
	}
	if ( hostFault == 20 && size ) rgba[size - 4] ^= 1;
	if ( hostFault == 21 && format == IDT3_TGA && ( file[17] & 0x20 ) && width <= 4096 ) {
		for ( i = 0; i < height / 2; i++ ) {
			byte	*top = rgba + i * width * 4, *bottom = rgba + ( height - 1 - i ) * width * 4;

			memcpy( row, top, width * 4 );
			memcpy( top, bottom, width * 4 );
			memcpy( bottom, row, width * 4 );
		}
	}
	return 0;
}
