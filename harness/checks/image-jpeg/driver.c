/*
 * Loads JPEG files and prints one line for each: messages, errors, size and a
 * hash of the pixels. This is the C arm, linked with tr_image_jpg.c and
 * libjpeg; the Rust arm is drive.rs, calling formats::image::jpeg natively
 * (E5 re-root), and check.py compares the lines.
 *
 * usage: driver FAULT LIST     (LIST is a file with one path per line)
 *
 * Blocks have MARGIN zeros on both sides, which neither reader should
 * need. New memory is filled with 0xa5: pixels never written keep it.
 * R_LoadJPG sets nothing when there is no picture, so pic starts NULL and
 * the sides -1.
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderercommon/tr_common.h"

#define MARGIN	8192

refimport_t		ri;
int				hostFault;

static jmp_buf		dropped;
static const char	*root;

static byte *Block( int size, int fill ) {
	byte	*block = malloc( size + 2 * MARGIN );

	if ( !block ) {
		printf( "no memory" );
		exit( 1 );
	}
	memset( block, 0, size + 2 * MARGIN );
	memset( block + MARGIN, fill, size );
	return block + MARGIN;
}
static void *Malloc( int size ) { return Block( size, 0xa5 ); }
static void Free( void *block ) { free( (byte *)block - MARGIN ); }

static long ReadFile( const char *name, void **buffer ) {
	char	path[1024];
	FILE	*file;
	long	length;

	Com_sprintf( path, sizeof( path ), "%s/%s", root, name );
	file = fopen( path, "rb" );
	*buffer = NULL;
	if ( !file ) {
		return -1;
	}
	fseek( file, 0, SEEK_END );
	length = ftell( file );
	rewind( file );
	*buffer = Block( length, 0 );
	fread( *buffer, 1, length, file );
	fclose( file );
	return length;
}

static void QDECL Printf( int level, const char *format, ... ) {
	char	text[2048];
	va_list	arguments;

	va_start( arguments, format );
	vsnprintf( text, sizeof( text ), format, arguments );
	va_end( arguments );
	printf( "[%d %.*s] ", level, (int)strcspn( text, "\n" ), text );
}
static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	va_list	arguments;

	printf( "error %d ", level );
	va_start( arguments, format );
	vprintf( format, arguments );
	va_end( arguments );
	longjmp( dropped, 1 );
}

static void Load( const char *name ) {
	byte	*pic = NULL;
	int		width = -1, height = -1;
	int		i;

	printf( "%s: ", name );
	if ( setjmp( dropped ) ) {
		printf( "\n" );
		return;
	}
	R_LoadJPG( name, &pic, &width, &height );
	if ( pic ) {
		uint64_t	hash = 0xcbf29ce484222325;

		for ( i = 0; i < width * height * 4; i++ ) {
			hash = ( hash ^ pic[i] ) * 0x100000001b3;
		}
		printf( "%dx%d %016llx", width, height, (unsigned long long)hash );
		Free( pic );
	} else {
		printf( "%dx%d no picture", width, height );
	}
	printf( "\n" );
}

int main( int argc, char **argv ) {
	char	line[1024];
	FILE	*list = fopen( argv[2], "r" );
	static char	directory[1024];

	hostFault = atoi( argv[1] );
	Q_strncpyz( directory, argv[2], sizeof( directory ) );
	*strrchr( directory, '/' ) = 0;
	root = directory;
	ri.Malloc = Malloc;
	ri.Free = Free;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = Free;
	ri.Printf = Printf;
	ri.Error = Error;
	while ( fgets( line, sizeof( line ), list ) ) {
		line[strcspn( line, "\n" )] = 0;
		Load( line );
	}
	printf( "done\n" );
	return 0;
}
