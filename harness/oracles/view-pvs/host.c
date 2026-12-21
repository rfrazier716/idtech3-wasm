/* Minimal engine host for the view-PVS oracle (copied from the collision oracle). */
#include "host.h"

int		hostFault;
jmp_buf	hostError;
char	hostErrorText[1024];
int		hostBotDebugCalls;
int		hostBotDebugLastVal;

static cvar_t	vars[64];
static int		numVars;
static char		mapRoot[1024];

/* Bump allocator backing Hunk_Alloc so C cm_load.c never exhausts memory. */
#define HUNK_SIZE (32 * 1024 * 1024)
static byte		*hunkMem;
static size_t	hunkUsed;

void Host_Init( void ) {
	if ( !hunkMem ) {
		hunkMem = (byte *)malloc( HUNK_SIZE );
		if ( !hunkMem ) {
			fprintf( stderr, "failed to allocate hunk\n" );
			exit( 2 );
		}
	}
	hunkUsed = 0;
}

void Host_ResetHunk( void ) {
	hunkUsed = 0;
}

void Host_SetMapRoot( const char *dir ) {
	Q_strncpyz( mapRoot, dir, sizeof( mapRoot ) );
}

void *Hunk_Alloc( int size, ha_pref preference ) {
	size_t aligned;
	void *ptr;
	(void)preference;
	if ( size <= 0 ) {
		size = 1;
	}
	aligned = ( (size_t)size + 15u ) & ~15u;
	if ( hunkUsed + aligned > HUNK_SIZE ) {
		fprintf( stderr, "hunk overflow (%zu + %zu)\n", hunkUsed, aligned );
		exit( 2 );
	}
	ptr = hunkMem + hunkUsed;
	memset( ptr, 0, aligned );
	hunkUsed += aligned;
	return ptr;
}

void *Z_Malloc( int size ) { return calloc( 1, size > 0 ? (size_t)size : 1u ); }
void Z_Free( void *block ) { free( block ); }

long FS_ReadFile( const char *qpath, void **buffer ) {
	char full[2048];
	FILE *f;
	long len;
	void *data;

	if ( buffer ) {
		*buffer = NULL;
	}
	if ( !qpath || !qpath[0] ) {
		return -1;
	}
	if ( qpath[0] == '/' ) {
		Q_strncpyz( full, qpath, sizeof( full ) );
	} else {
		Com_sprintf( full, sizeof( full ), "%s/%s", mapRoot, qpath );
	}
	f = fopen( full, "rb" );
	if ( !f ) {
		return -1;
	}
	fseek( f, 0, SEEK_END );
	len = ftell( f );
	fseek( f, 0, SEEK_SET );
	if ( len < 0 ) {
		fclose( f );
		return -1;
	}
	data = malloc( (size_t)len + 1u );
	if ( !data ) {
		fclose( f );
		return -1;
	}
	if ( len > 0 && fread( data, 1, (size_t)len, f ) != (size_t)len ) {
		free( data );
		fclose( f );
		return -1;
	}
	((byte *)data)[len] = 0;
	fclose( f );
	if ( buffer ) {
		*buffer = data;
	}
	return len;
}

void FS_FreeFile( void *buffer ) {
	free( buffer );
}

void Com_Printf( const char *format, ... ) {
	(void)format;
}

void Com_DPrintf( const char *format, ... ) {
	(void)format;
}

void Com_Error( int level, const char *format, ... ) {
	va_list args;
	(void)level;
	va_start( args, format );
	Q_vsnprintf( hostErrorText, sizeof( hostErrorText ), format, args );
	va_end( args );
	longjmp( hostError, 1 );
}

cvar_t *Cvar_Get( const char *name, const char *value, int flags ) {
	int i;
	(void)flags;
	for ( i = 0; i < numVars; i++ ) {
		if ( !Q_stricmp( vars[i].name, name ) ) {
			return &vars[i];
		}
	}
	vars[numVars].name = strdup( name );
	vars[numVars].resetString = strdup( value );
	vars[numVars].string = strdup( value );
	vars[numVars].integer = atoi( value );
	vars[numVars].value = (float)atof( value );
	return &vars[numVars++];
}

void Cvar_Set( const char *name, const char *value ) {
	cvar_t *var = Cvar_Get( name, value, 0 );
	var->string = strdup( value );
	var->integer = atoi( value );
	var->value = (float)atof( value );
}

void BotDrawDebugPolygons( void (*drawPoly)(int color, int numPoints, float *points), int value ) {
	(void)drawPoly;
	hostBotDebugCalls++;
	hostBotDebugLastVal = value;
}
