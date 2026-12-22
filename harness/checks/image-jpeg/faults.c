/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderercommon/tr_common.h"
#include "renderercommon/tr_image_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

static uint32_t	width, height;

WRAP( void, idt3_rs_jpeg_free, ( idt3_jpeg_t *jpeg ) ) {
	__real_idt3_rs_jpeg_free( jpeg );
}

WRAP( idt3_jpeg_t *, idt3_rs_jpeg_start, ( const byte *file, size_t length, idt3_jpeg_report_t *report ) ) {
	idt3_jpeg_t		*jpeg = __real_idt3_rs_jpeg_start( file, length, report );
	const uint32_t	side = report->width;

	width = report->width;
	height = report->height;
	switch ( hostFault ) {
	case 1: report->warning[0] = 0; break;
	case 2: report->width = report->height; report->height = side; break;
	case 3: report->error[0] = 0; break;
	case 4:
		if ( jpeg && report->warning[0] ) {
			__real_idt3_rs_jpeg_free( jpeg );
			return NULL;
		}
		break;
	}
	return jpeg;
}

WRAP( void, idt3_rs_jpeg_finish, ( idt3_jpeg_t *jpeg, const byte *file, size_t length, byte *rgba,
		idt3_jpeg_report_t *report ) ) {
	const size_t	size = (size_t)width * height * 4;
	size_t			i;

	__real_idt3_rs_jpeg_finish( jpeg, file, length, rgba, report );
	switch ( hostFault ) {
	case 5: report->warning[0] = 0; break;
	case 6: report->error[0] = 0; break;
	case 7: rgba[size - 4] ^= 1; break;
	case 8:
		for ( i = 0; i < size; i += 4 ) {
			const byte	red = rgba[i];

			rgba[i] = rgba[i + 2];
			rgba[i + 2] = red;
		}
		break;
	case 9: memset( rgba + size - width * 4, 0, width * 4 ); break;
	case 10: if ( rgba[1] == 128 ) rgba[1] = 127; break;
	}
}
