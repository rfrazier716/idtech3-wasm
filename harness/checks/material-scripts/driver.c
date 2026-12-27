/*
 * Loads sets of material scripts with the renderer's own code, looks names up,
 * and prints one line per case: what was found and what the engine printed.
 * This is the C reference arm (IDT3_C_SHADER_TEXT); drive.rs mirrors its
 * lines from rust/render natively. The lines have to be equal.
 *
 * usage: driver FAULT CORPUS [SETS]
 * CORPUS/sets names the directories; in each, `files` is the list the file
 * system reports and `names` has the names to look up.
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

#ifdef IDT3_C_SHADER_TEXT
/* An unclosed quote makes the C parser read on behind the end of the text,
   where it finds remains of the text before compression. Here it finds zeros,
   so that the result is defined. */
#include "qcommon/q_shared.h"
static int CompressAndClear( char *text ) {
	const size_t	before = strlen( text );
	const int		after = COM_Compress( text );

	memset( text + after, 0, before - after );
	return after;
}
#define COM_Compress CompressAndClear
#endif

#include "renderergl2/tr_shader.c"

refimport_t		ri;
int				hostFault;
static jmp_buf	hostError;
static char		directory[1024];

#define HASH_START	14695981039346656037ull
static uint64_t	printed = HASH_START;

static uint64_t Hash( uint64_t hash, const char *text ) {
	for ( ; *text; text++ ) {
		hash = ( hash ^ (byte)*text ) * 1099511628211ull;
	}
	return hash;
}

static char *Load( const char *name, long *length ) {
	char	path[2048];
	char	*data;
	FILE	*f;

	snprintf( path, sizeof( path ), "%s/%s", directory, name );
	f = fopen( path, "rb" );
	if ( !f ) {
		return NULL;
	}
	fseek( f, 0, SEEK_END );
	*length = ftell( f );
	rewind( f );
	data = calloc( *length + 16, 1 );
	fread( data, 1, *length, f );
	fclose( f );
	return data;
}

static char **Lines( const char *name, int *count ) {
	long	length;
	char	*text = Load( name, &length );
	char	**lines = calloc( length + 1, sizeof( *lines ) );

	*count = 0;
	for ( char *line = text; *line; ) {
		char *end = strchr( line, '\n' );

		*end = 0;
		lines[( *count )++] = line;
		line = end + 1;
	}
	return lines;
}

static void QDECL Printf( int level, const char *format, ... ) {
	char	text[MAXPRINTMSG];
	va_list	args;

	va_start( args, format );
	vsnprintf( text, sizeof( text ), format, args );
	va_end( args );
	if ( getenv( "VERBOSE" ) ) {
		printf( "    | %d %s\n", level, text );
	}
	printed = Hash( ( printed ^ level ) * 31, text );
}

static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	printf( "error %d %s\n", level, format );
	longjmp( hostError, 1 );
}

static long ReadFile( const char *name, void **buffer ) {
	long	length = -1;
	char	*data = Load( name, &length );

	if ( buffer ) {
		*buffer = data;
	} else {
		free( data );
	}
	return length;
}

static char **ListFiles( const char *path, const char *extension, int *count ) {
	if ( strcmp( path, "scripts" ) || strcmp( extension, ".shader" ) ) {
		exit( 3 );
	}
	return Lines( "files", count );
}

static void FreeFileList( char **list ) { free( list ); }
static void *HunkAlloc( int size, ha_pref preference ) { return calloc( size + 16, 1 ); }

int main( int argc, char **argv ) {
	char	**sets;
	int		numSets;

	ri.Printf = Printf;
	ri.Error = Error;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = free;
	ri.FS_ListFiles = ListFiles;
	ri.FS_FreeFileList = FreeFileList;
	ri.Hunk_Alloc = HunkAlloc;

	hostFault = atoi( argv[1] );
	strcpy( directory, argv[2] );
	sets = Lines( "sets", &numSets );
	if ( argc > 3 ) {
		numSets = MIN( numSets, atoi( argv[3] ) );
	}
	for ( int i = 0; i < numSets; i++ ) {
		char	**names;
		int		numNames;

		snprintf( directory, sizeof( directory ), "%s/%s", argv[2], sets[i] );
		names = Lines( "names", &numNames );
		printed = HASH_START;
		if ( setjmp( hostError ) ) {
			continue;
		}
		ScanAndLoadShaderFiles();
		printf( "%s scan printed %016llx\n", sets[i], (unsigned long long)printed );
		for ( int n = 0; n < numNames; n++ ) {
			const char *text = FindShaderInShaderText( names[n] );

			if ( text ) {
				printf( "%s %d found %d %016llx\n", sets[i], n, (int)strlen( text ),
					(unsigned long long)Hash( HASH_START, text ) );
			} else {
				printf( "%s %d unknown\n", sets[i], n );
			}
		}
	}
	printf( "done\n" );
	return 0;
}
