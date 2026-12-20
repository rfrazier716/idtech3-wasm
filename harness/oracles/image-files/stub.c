/* A library that does nothing, for the negative test. */
#include "renderercommon/tr_common.h"
#include "renderercommon/tr_image_rust.h"

uint32_t idt3_rs_image_open( uint32_t format, const byte *file, size_t length, idt3_found_t *found ) {
	memset( found, 0, sizeof( *found ) );
	return 0;
}
uint32_t idt3_rs_image_decode( uint32_t format, const byte *file, size_t length, byte *rgba ) { return 0; }
