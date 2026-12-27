/*
 * Loads picture files and prints one line for each: messages, errors, size and
 * a hash of the pixels. This is the C reference arm, linked with the C
 * readers; drive.rs mirrors its lines from rust/formats natively. The
 * lines have to be equal.
 *
 * usage: driver FAULT LIST     (LIST is a file with one path per line)
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderercommon/tr_common.h"

// Around every block, so that reads next to it always see the same.
#define MARGIN	4096

refimport_t		ri;
int				hostFault;

static jmp_buf	dropped;
static int		blocks, lastLength;
static qboolean	cutPCX;
static const char	*root;

static byte *Block( int size, int fill ) {
	byte	*block = malloc( size + 2 * MARGIN );

	if ( !block ) {
		printf( "no memory" );
		exit( 1 );
	}
	memset( block, fill, size + 2 * MARGIN );
	blocks++;
	return block + MARGIN;
}
static void *Malloc( int size ) { return Block( size, 0xa5 ); }
static void Free( void *block ) {
	// C goes on after a PCX that is cut off, and frees its memory twice.
	if ( !cutPCX ) {
		free( (byte *)block - MARGIN );
	}
	blocks--;
}

static long ReadFile( const char *name, void **buffer ) {
	char	path[1024];
	FILE	*file;

	Com_sprintf( path, sizeof( path ), "%s/%s", root, name );
	file = fopen( path, "rb" );
	*buffer = NULL;
	if ( !file ) {
		return -1;
	}
	fseek( file, 0, SEEK_END );
	lastLength = ftell( file );
	rewind( file );
	*buffer = Block( lastLength, 0 );
	fread( *buffer, 1, lastLength, file );
	fclose( file );
	return lastLength;
}

static void QDECL Printf( int level, const char *format, ... ) {
	char	text[2048];
	va_list	arguments;

	va_start( arguments, format );
	vsnprintf( text, sizeof( text ), format, arguments );
	va_end( arguments );
	if ( !cutPCX ) {
		printf( "[%d %.*s] ", level, (int)strcspn( text, "\n" ), text );
	}
	cutPCX |= !strncmp( text, "PCX file truncated", 18 );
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
	static const struct {
		const char	*ending;
		void		( *load )( const char *name, byte **pic, int *width, int *height );
	} readers[] = { { "png", R_LoadPNG }, { "tga", R_LoadTGA }, { "pcx", R_LoadPCX }, { "bmp", R_LoadBMP } };
	byte		*pic = (byte *)1;
	int			width = -1, height = -1;
	int			i;

	printf( "%s: ", name );
	blocks = 0;
	cutPCX = qfalse;
	if ( setjmp( dropped ) ) {
		printf( "\n" );
		return;
	}
	for ( i = 0; i < ARRAY_LEN( readers ); i++ ) {
		if ( !Q_stricmp( COM_GetExtension( name ), readers[i].ending ) ) {
			readers[i].load( name, &pic, &width, &height );
		}
	}
	if ( cutPCX ) {
		printf( "\n" );
		return;
	}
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
	// A file that is refused as a PCX is never given back by C.
	if ( blocks && pic ) {
		printf( " %d blocks left", blocks );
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
