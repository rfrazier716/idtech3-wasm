/* A library that does nothing, for the negative test. */
#include "renderercommon/tr_common.h"
#include "renderercommon/tr_image_rust.h"

uint32_t idt3_rs_image_open( uint32_t format, const byte *file, size_t length, idt3_found_t *found ) {
	memset( found, 0, sizeof( *found ) );
	return 0;
}
uint32_t idt3_rs_image_decode( uint32_t format, const byte *file, size_t length, byte *rgba ) { return 0; }

idt3_jpeg_t *idt3_rs_jpeg_start( const byte *file, size_t length, idt3_jpeg_report_t *report ) {
	memset( report, 0, sizeof( *report ) );
	return NULL;
}
void idt3_rs_jpeg_finish( idt3_jpeg_t *jpeg, const byte *file, size_t length, byte *rgba, idt3_jpeg_report_t *report ) {
	memset( report, 0, sizeof( *report ) );
}
void idt3_rs_jpeg_free( idt3_jpeg_t *jpeg ) {}
