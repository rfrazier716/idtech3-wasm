/* What files.c needs from the rest of the engine. Both builds use the same. */
#include <sys/stat.h>
#include "host.h"

int			hostFault;
jmp_buf		hostError;
char		hostErrorText[1024];

static cvar_t	vars[64];
static int		numVars;
static cvar_t	protocol, legacyProtocol;

cvar_t		*com_basegame, *com_standalone, *com_journal;
cvar_t		*com_protocol = &protocol, *com_legacyprotocol = &legacyProtocol;
fileHandle_t com_journalDataFile;
qboolean	com_fullyInitialized;
int			demo_protocols[] = { 67, 66, 0 };

void Host_Init( void ) {
	protocol.integer = 71;
	legacyProtocol.integer = 68;
	com_basegame = Cvar_Get( "com_basegame", "base", 0 );
	com_standalone = Cvar_Get( "com_standalone", "1", 0 );
}

void Com_Printf( const char *format, ... ) {
	char	text[MAXPRINTMSG];
	va_list	args;

	va_start( args, format );
	Q_vsnprintf( text, sizeof( text ), format, args );
	va_end( args );
	Host_Printed( text );
}

void Com_DPrintf( const char *format, ... ) {
	char	text[MAXPRINTMSG];
	va_list	args;

	va_start( args, format );
	Q_vsnprintf( text, sizeof( text ), format, args );
	va_end( args );
	Host_Printed( text );
}

void Com_Error( int level, const char *format, ... ) {
	va_list args;

	va_start( args, format );
	Q_vsnprintf( hostErrorText, sizeof( hostErrorText ), format, args );
	va_end( args );
	longjmp( hostError, 1 );
}

cvar_t *Cvar_Get( const char *name, const char *value, int flags ) {
	int i;

	for ( i = 0; i < numVars; i++ ) {
		if ( !Q_stricmp( vars[i].name, name ) ) {
			return &vars[i];
		}
	}
	vars[numVars].name = strdup( name );
	vars[numVars].resetString = strdup( value );
	vars[numVars].string = strdup( value );
	vars[numVars].integer = atoi( value );
	return &vars[numVars++];
}

void Cvar_Set( const char *name, const char *value ) {
	cvar_t *var = Cvar_Get( name, value, 0 );

	if ( strcmp( var->string, value ) ) {
		var->modified = qtrue;
	}
	var->string = strdup( value );
	var->integer = atoi( value );
}

char *Cvar_VariableString( const char *name ) { return Cvar_Get( name, "", 0 )->string; }
void Cvar_ForceReset( const char *name ) { Cvar_Set( name, "" ); }
void Com_StartupVariable( const char *match ) {}
qboolean Com_SafeMode( void ) { return qtrue; }
void Com_GameRestart( int feed, qboolean disconnect ) { FS_Restart( feed ); }
void Com_AppendCDKey( const char *filename ) {}
void Com_ReadCDKey( const char *filename ) {}
void S_ClearSoundBuffer( void ) {}

void *Z_Malloc( int size ) { return calloc( 1, size ); }
void *S_Malloc( int size ) { return calloc( 1, size ); }
void Z_Free( void *block ) { free( block ); }
char *CopyString( const char *text ) { return strdup( text ); }
// not zeros, so that a missing terminator shows
void *Hunk_AllocateTempMemory( int size ) { return memset( malloc( size ), 0xff, size ); }
void Hunk_FreeTempMemory( void *block ) { free( block ); }
void Hunk_ClearTempMemory( void ) {}

char *Sys_DefaultInstallPath( void ) { return ""; }
char *Sys_DefaultHomeConfigPath( void ) { return ""; }
char *Sys_DefaultHomeDataPath( void ) { return ""; }
char *Sys_DefaultHomeStatePath( void ) { return ""; }
char *Sys_SteamPath( void ) { return ""; }
char *Sys_GogPath( void ) { return ""; }
char *Sys_MicrosoftStorePath( void ) { return ""; }
void Sys_InitPIDFile( const char *gamedir ) {}
void Sys_RemovePIDFile( const char *gamedir ) {}
qboolean Sys_OpenFolderInFileManager( const char *path, qboolean create ) { return qtrue; }
qboolean Sys_DllExtension( const char *name ) { return qfalse; }
qboolean Sys_Mkdir( const char *path ) { return qtrue; }
FILE *Sys_Mkfifo( const char *path ) { return NULL; }
