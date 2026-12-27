/*
 * Calls the engine's file functions and prints one line per case, with a hash
 * of what was read and of everything the engine printed. This is the C
 * reference arm; drive.rs mirrors its cases from rust/vfs natively. The
 * lines have to be equal.
 *
 * usage: driver FAULT CORPUS DIST [SECTION]
 */
#include <stdio.h>
#include <setjmp.h>
#include "host.h"

#define MAX_NAMES	20000

static char		*names[MAX_NAMES], *patterns[MAX_NAMES];
static int		numNames, numPatterns;
static unsigned	randomState = 1;
static char		corpus[MAX_OSPATH];
static const char *section;

static int Random( int limit ) {
	randomState = randomState * 1103515245u + 12345u;
	return ( randomState >> 8 ) % limit;
}

static uint64_t Hash( uint64_t hash, const void *data, int length ) {
	const byte *bytes = data;

	for ( int i = 0; i < length; i++ ) {
		hash = ( hash ^ bytes[i] ) * 1099511628211ull;
	}
	return hash;
}
#define HASH_START	14695981039346656037ull

// Com_Printf of the engine ends up here
static uint64_t	printed = HASH_START;
void Host_Printed( const char *text ) {
	if ( getenv( "VERBOSE" ) ) {
		printf( "    | %s", text );
	}
	printed = Hash( printed, text, strlen( text ) );
}

#define CASE( ... ) do { printf( "%s ", section ); printf( __VA_ARGS__ ); \
	printf( " printed %016llx\n", (unsigned long long)printed ); printed = HASH_START; } while ( 0 )

// Runs a call that may raise an error.
#define TRY( call ) do { if ( !setjmp( hostError ) ) { call; } else { \
	CASE( "ERROR %s", hostErrorText ); } } while ( 0 )

static int ReadLines( const char *name, char **lines ) {
	char	path[MAX_OSPATH], line[1024];
	int		count = 0;
	FILE	*f;

	Com_sprintf( path, sizeof( path ), "%s/%s", corpus, name );
	f = fopen( path, "rb" );
	while ( f && count < MAX_NAMES && fgets( line, sizeof( line ), f ) ) {
		line[strcspn( line, "\n" )] = 0;
		lines[count++] = strdup( line );
	}
	if ( !count ) {
		fprintf( stderr, "cannot read %s\n", path );
		exit( 2 );
	}
	fclose( f );
	return count;
}

/* Reads to the end in pieces. Errors are all the same: their numbers were
   never looked at. */
static uint64_t ReadAll( fileHandle_t f, int piece, int *total ) {
	static byte	buffer[1 << 20];
	uint64_t	hash = HASH_START;
	int			count;

	*total = 0;
	while ( ( count = FS_Read( buffer, piece, f ) ) > 0 ) {
		hash = Hash( hash, buffer, count );
		*total += count;
		if ( count < piece ) {
			break;
		}
	}
	if ( count < 0 ) {
		*total = -1 - *total;
	}
	return hash;
}

static void Lookup( const char *name ) {
	static const int	pieces[] = { 1 << 20, 1 << 20, 40000, 16384, 777 };
	fileHandle_t		f = 99;
	int					length, exists, total = 0, checksum = 0, inPack;
	uint64_t			hash = 0;
	void				*buffer = NULL;

	exists = FS_FOpenFileRead( name, NULL, qfalse );
	length = FS_FOpenFileRead( name, &f, Random( 2 ) );
	if ( f ) {
		hash = ReadAll( f, pieces[Random( ARRAY_LEN( pieces ) )], &total );
		checksum = FS_FTell( f );
		FS_FCloseFile( f );
	}
	CASE( "%s: exists %d length %d handle %d read %d to %d %016llx", name, exists, length, f, total,
		total < 0 ? 0 : checksum, (unsigned long long)hash );
	checksum = 0;
	inPack = FS_FileIsInPAK( name, &checksum );
	length = FS_ReadFile( name, &buffer );
	hash = 0;
	if ( buffer ) {
		hash = total < 0 ? 0 : Hash( HASH_START, buffer, length + 1 );
		FS_FreeFile( buffer );
	}
	CASE( "%s: in pack %d %d file %d %016llx null %ld", name, inPack, checksum, length,
		(unsigned long long)hash, FS_ReadFile( name, NULL ) );
}

static void Packs( void ) {
	FS_Path_f();
	CASE( "path" );
	CASE( "loaded %s | %s | %s", FS_LoadedPakChecksums(), FS_LoadedPakNames(),
		FS_LoadedPakPureChecksums() );
}

static void References( void ) {
	CASE( "referenced %s | %s | %s", FS_ReferencedPakChecksums(), FS_ReferencedPakNames(),
		FS_ReferencedPakPureChecksums() );
}

static void List( const char *path, const char *extension, char *filter, int strip, int loose ) {
	int			count = -1;
	char		**list = FS_ListFilteredFiles( path, extension, filter, &count, strip, loose );
	uint64_t	hash = HASH_START;

	for ( int i = 0; i < count; i++ ) {
		hash = Hash( hash, list[i], strlen( list[i] ) + 1 );
		Host_Printed( va( "%s\n", list[i] ) );
	}
	CASE( "list '%s' '%s' '%s' %d %d: %d, ends %d, %016llx", path, extension ? extension : "-",
		filter ? filter : "-", strip, loose, count, list && !list[count], (unsigned long long)hash );
	FS_FreeFileList( list );
}

static void Lists( void ) {
	static const char *const paths[] = { "", "maps", "maps/", "scripts", "models", "models/players",
		"models/players/sarge", "MODELS\\players", "models/pl", "a/b", "nowhere", "textures/base_wall/" };
	static const char *const extensions[] = { "", ".bsp", "bsp", "/", ".shader", ".TGA", ".cfg", "gz",
		".tga" };
	char buffer[400];

	for ( int i = 0; i < ARRAY_LEN( paths ); i++ ) {
		for ( int j = 0; j < ARRAY_LEN( extensions ); j++ ) {
			// FS_ListFilteredFiles looks in front of an empty path
			if ( paths[i][0] ) {
				List( paths[i], extensions[j], NULL, Random( 2 ), Random( 2 ) );
			}
			Com_Memset( buffer, 0, sizeof( buffer ) );
			if ( paths[i][0] ) {
				const int count = FS_GetFileList( paths[i], extensions[j], buffer, sizeof( buffer ) );
				CASE( "get %s %s: %d %016llx", paths[i], extensions[j], count,
					(unsigned long long)Hash( HASH_START, buffer, sizeof( buffer ) ) );
			}
		}
	}
	List( "maps", NULL, NULL, 1, 0 );
	for ( int i = 0; i < numPatterns; i++ ) {
		// names are only cut where the pattern makes sure they are long enough
		List( " ", "", patterns[i], 0, Random( 2 ) );
	}
	List( "maps", "", "maps/*", 1, 0 );
}

static void Modules( void ) {
	static const char *const modules[] = { "qagame", "cgame", "ui", "nothing" };

	for ( int i = 0; i < 8; i++ ) {
		void	*where = NULL;
		char	found[MAX_OSPATH];
		int		kind, steps = 0;

		do {
			found[0] = 0;
			kind = FS_FindVM( &where, found, sizeof( found ), modules[i / 2], i & 1 );
			if ( kind >= 0 ) {
				const char	*name = va( "vm/%s.qvm", modules[i / 2] );
				void		*buffer = NULL;
				const int	which = FS_Which( name, where );
				const int	length = FS_ReadFileDir( name, where, i & 2, &buffer );

				CASE( "module %s %d: %d '%s' which %d length %d %016llx", modules[i / 2], i & 1,
					kind, found, which, length,
					(unsigned long long)( buffer ? Hash( HASH_START, buffer, length ) : 0 ) );
				if ( buffer ) {
					FS_FreeFile( buffer );
				}
			}
		} while ( kind >= 0 && ++steps < 50 );
		CASE( "module %s %d: %d after %d", modules[i / 2], i & 1, kind, steps );
	}
}

static void Which( const char *name ) {
	Cmd_TokenizeString( va( "which \"%s\"", name ) );
	FS_Which_f();
	CASE( "which %s", name );
}

// Several open files, read and sought in turn.
static void Seeks( int rounds ) {
	for ( int round = 0; round < rounds; round++ ) {
		fileHandle_t	files[4];
		int				lengths[4];
		static byte		buffer[60000];

		for ( int i = 0; i < 4; i++ ) {
			do {
				lengths[i] = FS_FOpenFileByMode( names[Random( numNames )], &files[i], FS_READ );
			} while ( !files[i] );
		}
		for ( int step = 0; step < 30; step++ ) {
			const int	i = Random( 4 ), origin = Random( 3 );
			int			offset = Random( lengths[i] + 100 ), result = 0, count;

			if ( origin != FS_SEEK_SET || !Random( 8 ) ) {
				offset -= ( lengths[i] + 100 ) / ( 1 + Random( 3 ) );
			}
			if ( Random( 3 ) ) {
				result = FS_Seek( files[i], offset, origin );
			}
			Com_Memset( buffer, 0, sizeof( buffer ) );
			count = FS_Read( buffer, Random( sizeof( buffer ) ) >> Random( 16 ), files[i] );
			CASE( "seek file %d to %d from %d: %d, read %d to %d %016llx", files[i], offset, origin,
				result, count, FS_FTell( files[i] ),
				(unsigned long long)Hash( HASH_START, buffer, sizeof( buffer ) ) );
		}
		for ( int i = 0; i < 4; i++ ) {
			FS_FCloseFile( files[i] );
		}
	}
}

static void Everything( int lookups ) {
	Packs();
	FS_ClearPakReferences( 0 );
	for ( int i = 0; i < lookups; i++ ) {
		TRY( Lookup( names[Random( numNames )] ) );
		if ( i % 16 == 0 ) {
			References();
		}
		if ( i % 50 == 49 ) {
			FS_ClearPakReferences( Random( 8 ) );
		}
	}
	TRY( Modules() );
	References();
}

// Some of our checksums in another order, and some that we do not have.
static void ChoosePacks( char *sums, char *packNames, int size ) {
	char	all[2][BIG_INFO_STRING];
	char	*chosen[2][64], *next;
	int		count = 0;

	Q_strncpyz( all[0], FS_LoadedPakChecksums(), sizeof( all[0] ) );
	for ( next = strtok( all[0], " " ); next && count < 60; next = strtok( NULL, " " ) ) {
		chosen[0][count++] = next;
	}
	chosen[0][count++] = "12345";
	chosen[0][count++] = "-77";
	sums[0] = packNames[0] = 0;
	for ( int i = Random( count ) + 1; i > 0; i-- ) {
		static const char *const games[] = { "base/some", "mod/pak0", "baseq3/pak3", "missionpack/pak1",
			"../evil", "mod/a..\\b", "base/pak3", "base/pak0" };

		Q_strcat( sums, size, va( "%s ", chosen[0][Random( count )] ) );
		Q_strcat( packNames, size, va( "%s ", games[Random( ARRAY_LEN( games ) )] ) );
	}
}

static void Downloads( const char *sums, const char *packNames ) {
	char needed[1024];

	FS_PureServerSetReferencedPaks( sums, packNames );
	for ( int i = 0; i < 6; i++ ) {
		static const int	sizes[] = { 1024, 1024, 100, 60, 40, 30 };
		int					result;

		strcpy( needed, "untouched" );
		// too small a buffer is an error for the readable form
		result = FS_ComparePaks( needed, sizes[i], i != 1 );
		CASE( "needed %d of '%s' '%s': %d '%s'", sizes[i], sums, packNames, result, needed );
	}
}

static void Restart( const char *game, const char *baseGame, int feed ) {
	Cvar_Set( "fs_game", game );
	Cvar_Set( "fs_basegame", baseGame );
	FS_Restart( feed );
	CASE( "restart '%s' '%s' %d", game, baseGame, feed );
}

static void Start( const char *base, const char *home, const char *game ) {
	if ( FS_Initialized() ) {
		FS_PureServerSetLoadedPaks( "", "" );
		FS_PureServerSetReferencedPaks( "", "" );
		FS_Shutdown( qfalse );
	}
	Cvar_Set( "fs_basepath", base );
	Cvar_Set( "fs_homepath", home );
	Cvar_Set( "fs_homeconfigpath", home );
	Cvar_Set( "fs_homedatapath", home );
	Cvar_Set( "fs_homestatepath", home );
	Cvar_Set( "com_basegame", game );
	Cvar_Set( "fs_game", "" );
	Cvar_Set( "fs_basegame", "" );
	com_fullyInitialized = qfalse;
	TRY( FS_InitFilesystem() );
	com_fullyInitialized = qtrue;
	CASE( "started" );
}

int main( int argc, char **argv ) {
	const char	*only = argc > 4 ? argv[4] : NULL;
	char		path[MAX_OSPATH], home[MAX_OSPATH], *damaged[200], *damagedNames[20];

	hostFault = atoi( argv[1] );
	Q_strncpyz( corpus, argv[2], sizeof( corpus ) );
	numNames = ReadLines( "names.txt", names );
	numPatterns = ReadLines( "patterns.txt", patterns );
	Host_Init();
	Cvar_Set( "fs_debug", "1" );

#define SECTION( name ) if ( section = name, !only || !strcmp( only, name ) )
#define TREE() ( Com_sprintf( path, sizeof( path ), "%s/tree/install", corpus ), \
	Com_sprintf( home, sizeof( home ), "%s/tree/home", corpus ), Start( path, home, "base" ) )

	SECTION( "lookup" ) {
		TREE();
		Packs();
		for ( int i = 0; i < numNames; i++ ) {
			TRY( Lookup( names[i] ) );
			if ( i % 4 == 0 ) {
				Which( names[i] );
			}
		}
		References();
	}
	SECTION( "games" ) {
		static const char *const games[][2] = { { "mod", "" }, { "mod", "other" }, { "other", "mod" },
			{ "", "mod" }, { "BASE", "base" }, { "missing", "" } };

		TREE();
		for ( int i = 0; i < ARRAY_LEN( games ); i++ ) {
			char mods[2000] = "";

			TRY( Restart( games[i][0], games[i][1], i * 1000 ) );
			TRY( Everything( 60 ) );
			CASE( "mods %d %s", FS_GetFileList( "$modlist", "", mods, sizeof( mods ) ), mods );
		}
	}
	SECTION( "seek" ) {
		TREE();
		Seeks( 120 );
	}
	SECTION( "list" ) {
		TREE();
		TRY( Lists() );
	}
	SECTION( "pure" ) {
		TREE();
		TRY( Restart( "mod", "", 5 ) );
		for ( int round = 0; round < 40; round++ ) {
			char sums[2000], packNames[2000];

			ChoosePacks( sums, packNames, sizeof( sums ) );
			TRY( Downloads( sums, packNames ) );
			FS_PureServerSetLoadedPaks( sums, packNames );
			// same number: only reorders. Another one: mounts everything again
			TRY( FS_ConditionalRestart( round / 2, qfalse ) );
			CASE( "server %s", sums );
			TRY( Everything( 40 ) );
			if ( round % 8 == 0 ) {
				TRY( Lists() );
				Seeks( 2 );
			}
			Which( names[Random( numNames )] );
			if ( round % 3 == 0 ) {
				FS_PureServerSetLoadedPaks( "", "" );
				CASE( "disconnected" );
				Packs();
			}
		}
	}
	SECTION( "damaged" ) {
		const int count = ReadLines( "damaged.txt", damaged );
		const int files = ReadLines( "damaged-names.txt", damagedNames );

		TREE();
		FS_PureServerSetReferencedPaks( FS_LoadedPakChecksums(), FS_LoadedPakNames() );
		for ( int i = 0; i < count; i++ ) {
			Com_sprintf( path, sizeof( path ), "%s/damaged/%s", corpus, damaged[i] );
			Com_sprintf( home, sizeof( home ), "%s/base/pak.pk3", path );
			CASE( "%s expected %d", damaged[i], FS_CompareZipChecksum( home ) );
			Start( path, path, "base" );
			Packs();
			FS_PureServerSetReferencedPaks( FS_LoadedPakChecksums(), "base/pak" );
			CASE( "%s expected %d", damaged[i], FS_CompareZipChecksum( home ) );
			for ( int j = 0; j < files; j++ ) {
				for ( int k = 0; k < 3; k++ ) {
					TRY( Lookup( damagedNames[j] ) );
				}
			}
		}
	}
	SECTION( "build" ) {
		// every file of the build's own packs
		int		count, read = 0;
		char	**list;

		Start( argv[3], argv[3], "baseoa" );
		Packs();
		TRY( Modules() );
		list = FS_ListFilteredFiles( "", "", "*", &count, qfalse, qfalse );
		for ( int i = 0; i < count; i++ ) {
			if ( list[i][0] != '/' ) {		// those are on disk
				Lookup( list[i] );
				read++;
			}
		}
		FS_FreeFileList( list );
		List( "maps", ".bsp", NULL, 1, 0 );
		List( "models/players", "/", NULL, 1, 0 );
		List( "scripts", ".shader", NULL, 1, 0 );
		References();
		CASE( "total: %d files", read );
	}
	return 0;
}
