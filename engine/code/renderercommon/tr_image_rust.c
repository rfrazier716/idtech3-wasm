/*
 * idtech3-wasm: PNG, TGA, PCX, BMP, PVR and JPEG on top of rust/formats.
 * Replaces tr_image_png.c, tr_image_tga.c, tr_image_pcx.c, tr_image_bmp.c,
 * puff.c, tr_image_pvr.c, and R_LoadJPG with libjpeg's decoder.
 *
 * C reads the file, provides the memory for the pixels, and reports errors.
 */
#include "tr_common.h"
#include "tr_image_rust.h"

// A damaged TGA, BMP or PVR ends the game, a PCX is skipped with a message and
// a PNG silently, as is a PVR that cannot be laid out. Returns if the format only complains.
static void Report( idt3_format_t format, idt3_refusal_t refusal, uint32_t detail, int length,
					const byte *file, const char *name ) {
	switch ( format ) {
	case IDT3_PNG:
		if ( refusal == IDT3_SIZE ) {
			ri.Printf( PRINT_WARNING, "%s: invalid image size\n", name );
		}
		return;

	case IDT3_PCX:
		switch ( refusal ) {
		case IDT3_NO_HEADER:	ri.Printf( PRINT_ALL, "PCX truncated: %s\n", name ); return;
		case IDT3_CUT:			ri.Printf( PRINT_ALL, "PCX file truncated: %s\n", name ); return;
		case IDT3_NO_PALETTE:	ri.Printf( PRINT_ALL, "PCX missing palette: %s\n", name ); return;
		default:
			ri.Printf( PRINT_ALL, "Bad or unsupported pcx file %s (%dx%d@%d)\n", name,
				(unsigned short)( ( file[8] | file[9] << 8 ) + 1 ),
				(unsigned short)( ( file[10] | file[11] << 8 ) + 1 ), (signed char)file[3] );
			return;
		}

	case IDT3_TGA:
		switch ( refusal ) {
		case IDT3_NO_HEADER:	ri.Error( ERR_DROP, "LoadTGA: header too short (%s)", name );
		case IDT3_CUT:			ri.Error( ERR_DROP, "LoadTGA: file truncated (%s)", name );
		case IDT3_SIZE:			ri.Error( ERR_DROP, "LoadTGA: %s has an invalid image size", name );
		case IDT3_COLOR_MAP:	ri.Error( ERR_DROP, "LoadTGA: colormaps not supported" );
		case IDT3_DEPTH:
			if ( file[2] != 3 ) {
				ri.Error( ERR_DROP, "LoadTGA: Only 32 or 24 bit images supported (no colormaps)" );
			}
			ri.Error( ERR_DROP, "LoadTGA: illegal pixel_size '%u' in file '%s'", detail, name );
		default:				ri.Error( ERR_DROP, "LoadTGA: Only type 2 (RGB), 3 (gray), and 10 (RGB) TGA images supported" );
		}

	case IDT3_BMP:
		switch ( refusal ) {
		case IDT3_NO_HEADER:	ri.Error( ERR_DROP, "LoadBMP: header too short (%s)", name );
		case IDT3_CUT:			ri.Error( ERR_DROP, "LoadBMP: file truncated (%s)", name );
		case IDT3_SIZE:			ri.Error( ERR_DROP, "LoadBMP: %s has an invalid image size", name );
		case IDT3_OFFSET:		ri.Error( ERR_DROP, "LoadBMP: invalid offset value in header (%s)", name );
		case IDT3_FILE_SIZE:	ri.Error( ERR_DROP, "LoadBMP: header size does not match file size (%u vs. %u) (%s)", detail, length, name );
		case IDT3_COMPRESSED:	ri.Error( ERR_DROP, "LoadBMP: only uncompressed BMP files supported (%s)", name );
		case IDT3_DEPTH:
			if ( detail < 8 ) {
				ri.Error( ERR_DROP, "LoadBMP: monochrome and 4-bit BMP files not supported (%s)", name );
			}
			ri.Error( ERR_DROP, "LoadBMP: illegal pixel_size '%u' in file '%s'", detail, name );
		default:				ri.Error( ERR_DROP, "LoadBMP: only Windows-style BMP files supported (%s)", name );
		}

	case IDT3_PVR:
		switch ( refusal ) {
		case IDT3_CODING:		ri.Error( ERR_DROP, "LoadPVR: unsupported pixel type 0x%02x (%s)", detail, name );
		case IDT3_ARRANGEMENT:	ri.Error( ERR_DROP, "LoadPVR: unsupported image type 0x%02x (%s)", detail, name );
		case IDT3_NO_HEADER:	ri.Error( ERR_DROP, "LoadPVR: magic identifier does not match expected (%s)", name );
		default:				return;
		}
	}
}

static void LoadPicture( idt3_format_t format, const char *name, byte **pic, int *width, int *height ) {
	union {
		byte	*b;
		void	*v;
	} file;
	const int		length = ri.FS_ReadFile( name, &file.v );
	idt3_found_t	found;
	idt3_refusal_t	refusal;
	byte			*rgba = NULL;

	*pic = NULL;
	*width = *height = 0;
	if ( !file.b || length < 0 ) {
		return;
	}

	refusal = idt3_rs_image_open( format, file.b, length, &found );
	if ( !refusal ) {
		rgba = ri.Malloc( found.width * found.height * 4 );
		refusal = idt3_rs_image_decode( format, file.b, length, rgba );
	}
	if ( refusal ) {
		if ( rgba ) {
			ri.Free( rgba );
		}
		Report( format, refusal, found.detail, length, file.b, name );
	} else {
		if ( found.top_down ) {
			ri.Printf( PRINT_WARNING, "WARNING: '%s' TGA file header declares top-down image, ignoring\n", name );
		}
		*pic = rgba;
		*width = found.width;
		*height = found.height;
	}
	ri.FS_FreeFile( file.v );
}

void R_LoadPNG( const char *name, byte **pic, int *width, int *height ) {
	LoadPicture( IDT3_PNG, name, pic, width, height );
}

void R_LoadTGA( const char *name, byte **pic, int *width, int *height ) {
	LoadPicture( IDT3_TGA, name, pic, width, height );
}

void R_LoadPCX( const char *name, byte **pic, int *width, int *height ) {
	LoadPicture( IDT3_PCX, name, pic, width, height );
}

void R_LoadBMP( const char *name, byte **pic, int *width, int *height ) {
	LoadPicture( IDT3_BMP, name, pic, width, height );
}

void R_LoadPVR( const char *name, byte **pic, int *width, int *height ) {
	LoadPicture( IDT3_PVR, name, pic, width, height );
}

// libjpeg prints its first warning, and an error followed by the file name.
static void ReportJPG( const idt3_jpeg_report_t *report, const char *name ) {
	if ( report->warning[0] ) {
		ri.Printf( PRINT_ALL, "%s\n", report->warning );
	}
	if ( report->error[0] ) {
		ri.Printf( PRINT_ALL, "Error: %s", report->error );
		ri.Printf( PRINT_ALL, ", loading file %s\n", name );
	}
}

// As R_LoadJPG in tr_image_jpg.c: nothing is set without a picture, and an
// error at the very end still gives one.
void R_LoadJPG( const char *name, byte **pic, int *width, int *height ) {
	union {
		byte	*b;
		void	*v;
	} file;
	const int			length = ri.FS_ReadFile( name, &file.v );
	idt3_jpeg_report_t	report;
	idt3_jpeg_t			*jpeg;
	unsigned int		pixelcount;
	byte				*rgba;

	if ( !file.b || length < 0 ) {
		return;
	}
	jpeg = idt3_rs_jpeg_start( file.b, length, &report );
	ReportJPG( &report, name );
	if ( !jpeg ) {
		ri.FS_FreeFile( file.v );
		return;
	}
	pixelcount = report.width * report.height;
	if ( !report.width || !report.height || ( ( pixelcount * 4 ) / report.width ) / 4 != report.height
		|| pixelcount > 0x1FFFFFFF ) {
		ri.FS_FreeFile( file.v );
		idt3_rs_jpeg_free( jpeg );
		ri.Error( ERR_DROP, "LoadJPG: %s has an invalid image format: %dx%d*4=%d, components: %d", name,
			report.width, report.height, pixelcount * 4, 3 );
	}
	rgba = ri.Malloc( pixelcount * 4 );
	*width = report.width;
	*height = report.height;
	idt3_rs_jpeg_finish( jpeg, file.b, length, rgba, &report );
	*pic = rgba;
	ReportJPG( &report, name );
	ri.FS_FreeFile( file.v );
}
