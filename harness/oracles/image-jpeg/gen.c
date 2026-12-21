/*
 * Writes JPEG files with libjpeg 9f's own encoder, one for each line of a
 * list, so that the corpus has every coding the decoder knows: baseline,
 * extended, progressive, arithmetic, restart markers, sampling factors, color
 * spaces, one scan per component.
 *
 * usage: gen LIST DIRECTORY
 * A line: name width height pattern seed quality baseline space
 *         sampling0 sampling1 sampling2 sampling3 scans arith restart
 *         restart_rows optimize transform jfif adobe smoothing
 * sampling is h * 10 + v. Prints "skip NAME: message" for a setting the encoder
 * refuses.
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "jpeglib.h"

typedef struct {
	struct jpeg_error_mgr	pub;
	jmp_buf					back;
} failure_t;

static void Fail( j_common_ptr cinfo ) {
	longjmp( ( (failure_t *)cinfo->err )->back, 1 );
}

static unsigned	state;
static int Random( int range ) {
	state = state * 1103515245 + 12345;
	return (int)( ( state >> 8 ) % (unsigned)range );
}

// Sample of component c at x, y in one of a few kinds of picture.
static int Sample( int pattern, int x, int y, int c, int width, int height ) {
	switch ( pattern ) {
	case 0:		return Random( 256 );
	case 1:		return ( x * 255 / ( width > 1 ? width - 1 : 1 ) + y * 97 / ( height > 0 ? height : 1 ) + c * 60 ) & 255;
	case 2:		return ( ( x / 5 + y / 3 + c ) & 1 ) ? 230 : 20;
	case 3:		return 40 + c * 70;
	default:	return ( ( x * 4 + y * 2 + c * 50 ) & 255 ) ^ ( Random( 16 ) );
	}
}

// Every component in a scan of its own; Ss 0, Se 63.
static jpeg_scan_info	scans[MAX_COMPONENTS];

int main( int argc, char **argv ) {
	FILE	*list = fopen( argv[1], "r" );
	char	name[256], path[1024];
	int		width, height, pattern, seed, quality, baseline, space, sampling[4], scan, arith, restart,
			restartRows, optimize, transform, jfif, adobe, smoothing;

	while ( fscanf( list, "%255s %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %d", name, &width, &height,
			&pattern, &seed, &quality, &baseline, &space, &sampling[0], &sampling[1], &sampling[2], &sampling[3],
			&scan, &arith, &restart, &restartRows, &optimize, &transform, &jfif, &adobe, &smoothing ) == 21 ) {
		static const J_COLOR_SPACE	in[] = { JCS_GRAYSCALE, JCS_RGB, JCS_RGB, JCS_RGB, JCS_RGB, JCS_CMYK, JCS_CMYK };
		static const J_COLOR_SPACE	out[] = { JCS_GRAYSCALE, JCS_YCbCr, JCS_RGB, JCS_BG_YCC, JCS_BG_RGB, JCS_CMYK, JCS_YCCK };
		static const int			components[] = { 1, 3, 3, 3, 3, 4, 4 };
		struct jpeg_compress_struct	cinfo;
		failure_t					failure;
		unsigned char				*buffer = NULL, *row = NULL;
		unsigned long				size = 0;
		int							i, x, y;
		FILE						*file;

		state = seed;
		cinfo.err = jpeg_std_error( &failure.pub );
		failure.pub.error_exit = Fail;
		if ( setjmp( failure.back ) ) {
			char	message[JMSG_LENGTH_MAX];

			failure.pub.format_message( (j_common_ptr)&cinfo, message );
			printf( "skip %s: %s\n", name, message );
			jpeg_destroy_compress( &cinfo );
			free( row );
			free( buffer );
			continue;
		}
		jpeg_create_compress( &cinfo );
		jpeg_mem_dest( &cinfo, &buffer, &size );
		cinfo.image_width = width;
		cinfo.image_height = height;
		cinfo.input_components = components[space];
		cinfo.in_color_space = in[space];
		jpeg_set_defaults( &cinfo );
		jpeg_set_colorspace( &cinfo, out[space] );
		jpeg_set_quality( &cinfo, quality, baseline );
		for ( i = 0; i < cinfo.num_components; i++ ) {
			cinfo.comp_info[i].h_samp_factor = sampling[i] / 10;
			cinfo.comp_info[i].v_samp_factor = sampling[i] % 10;
		}
		cinfo.arith_code = arith;
		cinfo.optimize_coding = optimize;
		cinfo.smoothing_factor = smoothing;
		if ( restartRows ) {
			cinfo.restart_in_rows = restart;
		} else {
			cinfo.restart_interval = restart;
		}
		if ( transform ) {
			cinfo.color_transform = JCT_SUBTRACT_GREEN;
		}
		cinfo.write_JFIF_header = jfif;
		cinfo.write_Adobe_marker = adobe;
		if ( scan == 1 ) {
			jpeg_simple_progression( &cinfo );
		} else if ( scan == 2 ) {
			for ( i = 0; i < cinfo.num_components; i++ ) {
				scans[i].comps_in_scan = 1;
				scans[i].component_index[0] = i;
				scans[i].Ss = 0;
				scans[i].Se = 63;
				scans[i].Ah = scans[i].Al = 0;
			}
			cinfo.scan_info = scans;
			cinfo.num_scans = cinfo.num_components;
		}
		jpeg_start_compress( &cinfo, TRUE );
		row = malloc( width * cinfo.input_components );
		for ( y = 0; y < height; y++ ) {
			for ( x = 0; x < width; x++ ) {
				for ( i = 0; i < cinfo.input_components; i++ ) {
					row[x * cinfo.input_components + i] = Sample( pattern, x, y, i, width, height );
				}
			}
			jpeg_write_scanlines( &cinfo, &row, 1 );
		}
		jpeg_finish_compress( &cinfo );
		jpeg_destroy_compress( &cinfo );
		snprintf( path, sizeof( path ), "%s/%s", argv[2], name );
		file = fopen( path, "wb" );
		fwrite( buffer, 1, size, file );
		fclose( file );
		free( row );
		free( buffer );
	}
	printf( "done\n" );
	return 0;
}
