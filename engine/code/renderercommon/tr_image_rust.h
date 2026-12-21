/*
 * idtech3-wasm: picture files in rust/formats, through binder/src/image.rs.
 * Every function is listed in binder/seams.toml.
 */
#ifndef TR_IMAGE_RUST_H
#define TR_IMAGE_RUST_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef enum {
	IDT3_PNG,
	IDT3_TGA,
	IDT3_PCX,
	IDT3_BMP,
	IDT3_PVR
} idt3_format_t;

// Why there is no picture. Explained at Refusal in rust/formats/src/image.rs.
typedef enum {
	IDT3_ACCEPTED,
	IDT3_NO_HEADER,
	IDT3_CUT,
	IDT3_SIZE,
	IDT3_VARIANT,
	IDT3_COLOR_MAP,
	IDT3_DEPTH,			// detail: bits per pixel
	IDT3_FILE_SIZE,		// detail: bytes according to the header
	IDT3_OFFSET,
	IDT3_COMPRESSED,
	IDT3_NO_PALETTE,
	IDT3_DAMAGED,
	IDT3_CODING,		// detail: the kind of color
	IDT3_ARRANGEMENT	// detail: the order of pixels
} idt3_refusal_t;

typedef struct {
	uint32_t	width, height;
	uint32_t	detail;
	bool		top_down;	// the file asks for it, and does not get it
} idt3_found_t;

_Static_assert( sizeof( idt3_found_t ) == 16, "mirrored in image.rs" );
_Static_assert( offsetof( idt3_found_t, top_down ) == 12, "mirrored in image.rs" );

// Both return an idt3_refusal_t. The first finds the size, the second fills
// four bytes for each pixel.
uint32_t idt3_rs_image_open( uint32_t format, const byte *file, size_t length, idt3_found_t *found );
uint32_t idt3_rs_image_decode( uint32_t format, const byte *file, size_t length, byte *rgba );

#endif
