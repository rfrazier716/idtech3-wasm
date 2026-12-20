/* A file system that does nothing, for the negative test. */
#include "host.h"

static qboolean started;

qboolean FS_Initialized( void ) { return started; }
void FS_InitFilesystem( void ) { started = qtrue; }
void FS_Restart( int feed ) {}
qboolean FS_ConditionalRestart( int feed, qboolean disconnect ) { return qfalse; }
void FS_Shutdown( qboolean closemfp ) {}
void FS_Path_f( void ) {}
void FS_Which_f( void ) {}
qboolean FS_Which( const char *filename, void *searchPath ) { return qfalse; }
long FS_FOpenFileRead( const char *name, fileHandle_t *file, qboolean unique ) {
	if ( file ) *file = 0;
	return file ? -1 : 0;
}
// seeks need something that opens
int FS_FOpenFileByMode( const char *name, fileHandle_t *file, fsMode_t mode ) { *file = 1; return 0; }
int FS_Read( void *buffer, int length, fileHandle_t file ) { return 0; }
int FS_Seek( fileHandle_t file, long offset, int origin ) { return offset; }
int FS_FTell( fileHandle_t file ) { return 0; }
void FS_FCloseFile( fileHandle_t file ) {}
long FS_ReadFile( const char *name, void **buffer ) { if ( buffer ) *buffer = NULL; return -1; }
long FS_ReadFileDir( const char *name, void *path, qboolean unpure, void **buffer ) { *buffer = NULL; return -1; }
void FS_FreeFile( void *buffer ) {}
int FS_FileIsInPAK( const char *name, int *checksum ) { return -1; }
int FS_FindVM( void **start, char *found, int length, const char *name, int dll ) { return -1; }
char **FS_ListFilteredFiles( const char *path, const char *extension, char *filter, int *count,
		qboolean strip, qboolean loose ) { *count = 0; return NULL; }
int FS_GetFileList( const char *path, const char *extension, char *list, int size ) { return 0; }
void FS_FreeFileList( char **list ) {}
qboolean FS_CompareZipChecksum( const char *zipfile ) { return qfalse; }
qboolean FS_ComparePaks( char *needed, int length, qboolean dlstring ) { return qfalse; }
const char *FS_LoadedPakChecksums( void ) { return ""; }
const char *FS_LoadedPakNames( void ) { return ""; }
const char *FS_LoadedPakPureChecksums( void ) { return ""; }
const char *FS_ReferencedPakChecksums( void ) { return ""; }
const char *FS_ReferencedPakNames( void ) { return ""; }
const char *FS_ReferencedPakPureChecksums( void ) { return ""; }
void FS_ClearPakReferences( int flags ) {}
void FS_PureServerSetLoadedPaks( const char *sums, const char *names ) {}
void FS_PureServerSetReferencedPaks( const char *sums, const char *names ) {}
