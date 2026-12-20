/* Minimal deterministic engine host shared by the C, Rust, and stub sound oracle builds. */
#include "host.h"

int			hostFault;
jmp_buf		hostError;
char		hostErrorText[1024];

/* Engine globals referenced by snd_dma.c / snd_main.c / snd_rust.c. */
clientStatic_t		cls;
clientConnection_t	clc;
cvar_t				*cl_aviFrameRate;
cvar_t				*com_minimized;
cvar_t				*com_unfocused;

static cvar_t	vars[64];
static int		numVars;
static char		corpusRoot[1024];
static char		realRoot[1024];
static int		virtualMs;

/* Virtual DMA device parameters & ring buffer. */
static int		cfgRate = 22050;
static int		cfgChannels = 2;
static int		cfgBits = 16;
static int		cfgIsFloat = 0;
static int		cfgRingFrames = 8192;
static int		cfgSubChunk = 1;
static int		dmaPos = 0;

/* Virtual AVI audio capture state. */
static qboolean	aviRecording = qfalse;
static uint64_t	aviHash = 14695981039346656037ULL;
static size_t	aviBytes = 0;

/* Simple open file table for FS_FOpenFileRead / FS_Read / FS_Seek / FS_FTell / FS_FCloseFile. */
#define MAX_ORACLE_FILES 32
static FILE *openFiles[MAX_ORACLE_FILES];

uint64_t Host_FNV1a( const byte *data, size_t len ) {
	uint64_t h = 14695981039346656037ULL;
	size_t i;
	for ( i = 0; i < len; i++ ) {
		h ^= (uint64_t)data[i];
		h *= 1099511628211ULL;
	}
	return h;
}

void Host_Init( void ) {
	int i;
	for ( i = 0; i < MAX_ORACLE_FILES; i++ ) {
		if ( openFiles[i] ) {
			fclose( openFiles[i] );
			openFiles[i] = NULL;
		}
	}
	memset( &cls, 0, sizeof( cls ) );
	memset( &clc, 0, sizeof( clc ) );
	virtualMs = 0;
	aviRecording = qfalse;
	Host_ResetAviCapture();
	cl_aviFrameRate = Cvar_Get( "cl_aviFrameRate", "25", 0 );
	com_minimized = Cvar_Get( "com_minimized", "0", 0 );
	com_unfocused = Cvar_Get( "com_unfocused", "0", 0 );
}

void Host_SetRoots( const char *corpus_dir, const char *real_dir ) {
	Q_strncpyz( corpusRoot, corpus_dir ? corpus_dir : "", sizeof( corpusRoot ) );
	Q_strncpyz( realRoot, real_dir ? real_dir : "", sizeof( realRoot ) );
}

void Host_SetTime( int ms ) {
	virtualMs = ms;
}

void Host_AdvanceTime( int delta ) {
	virtualMs += delta;
}

void Host_SetFrameCount( int frame ) {
	cls.framecount = frame;
}

void Host_ConfigureDMA( int rate, int channels, int bits, int isfloat,
						int ring_frames, int submission_chunk ) {
	cfgRate = rate;
	cfgChannels = channels;
	cfgBits = bits;
	cfgIsFloat = isfloat;
	cfgRingFrames = ring_frames;
	cfgSubChunk = submission_chunk;
	dmaPos = 0;
}

void Host_SetDMAPos( int sample_pos ) {
	dmaPos = sample_pos;
}

void Host_SetAviRecording( qboolean active, int fps ) {
	char buf[32];
	aviRecording = active;
	clc.aviSoundFrameRemainder = 0.0f;
	Com_sprintf( buf, sizeof( buf ), "%d", fps );
	Cvar_Set( "cl_aviFrameRate", buf );
}

void Host_ResetAviCapture( void ) {
	aviHash = 14695981039346656037ULL;
	aviBytes = 0;
}

uint64_t Host_AviHash( size_t *bytes_out ) {
	if ( bytes_out ) {
		*bytes_out = aviBytes;
	}
	return aviHash;
}

/* Engine hooks required by sound code. */

int Com_Milliseconds( void ) {
	return virtualMs;
}

int Sys_Milliseconds( void ) {
	return virtualMs;
}

qboolean CL_VideoRecording( void ) {
	return aviRecording;
}

void CL_WriteAVIAudioFrame( const byte *pcmBuffer, int size ) {
	int i;
	if ( !pcmBuffer || size <= 0 ) {
		return;
	}
	for ( i = 0; i < size; i++ ) {
		aviHash ^= (uint64_t)pcmBuffer[i];
		aviHash *= 1099511628211ULL;
	}
	aviBytes += (size_t)size;
}

qboolean SNDDMA_Init( void ) {
	size_t bytes;
	dma.speed = cfgRate;
	dma.channels = cfgChannels;
	dma.samplebits = cfgBits;
	dma.isfloat = cfgIsFloat;
	dma.fullsamples = cfgRingFrames;
	dma.samples = cfgRingFrames * cfgChannels;
	dma.submission_chunk = cfgSubChunk;
	bytes = (size_t)dma.samples * (size_t)( dma.samplebits / 8 );
	dma.buffer = (byte *)calloc( 1, bytes > 0 ? bytes : 1u );
	dmaPos = 0;
	return dma.buffer != NULL ? qtrue : qfalse;
}

int SNDDMA_GetDMAPos( void ) {
	return dmaPos;
}

void SNDDMA_Shutdown( void ) {
	free( dma.buffer );
	dma.buffer = NULL;
	dmaPos = 0;
}

void SNDDMA_BeginPainting( void ) {}
void SNDDMA_Submit( void ) {}

static FILE *OpenPath( const char *qpath, long *len_out ) {
	char full[2048];
	FILE *f = NULL;
	long len;

	if ( !qpath || !qpath[0] ) {
		return NULL;
	}
	if ( qpath[0] == '/' ) {
		f = fopen( qpath, "rb" );
	} else {
		if ( corpusRoot[0] ) {
			Com_sprintf( full, sizeof( full ), "%s/%s", corpusRoot, qpath );
			f = fopen( full, "rb" );
		}
		if ( !f && realRoot[0] ) {
			Com_sprintf( full, sizeof( full ), "%s/%s", realRoot, qpath );
			f = fopen( full, "rb" );
		}
	}
	if ( !f ) {
		return NULL;
	}
	fseek( f, 0, SEEK_END );
	len = ftell( f );
	fseek( f, 0, SEEK_SET );
	if ( len < 0 ) {
		fclose( f );
		return NULL;
	}
	if ( len_out ) {
		*len_out = len;
	}
	return f;
}

long FS_ReadFile( const char *qpath, void **buffer ) {
	long len = 0;
	FILE *f;
	void *data;

	if ( buffer ) {
		*buffer = NULL;
	}
	f = OpenPath( qpath, &len );
	if ( !f ) {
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
	} else {
		free( data );
	}
	return len;
}

void FS_FreeFile( void *buffer ) {
	free( buffer );
}

long FS_FOpenFileRead( const char *filename, fileHandle_t *file, qboolean uniqueFILE ) {
	long len = 0;
	FILE *f;
	int i;
	(void)uniqueFILE;

	if ( file ) {
		*file = 0;
	}
	f = OpenPath( filename, &len );
	if ( !f ) {
		return -1;
	}
	for ( i = 1; i < MAX_ORACLE_FILES; i++ ) {
		if ( !openFiles[i] ) {
			openFiles[i] = f;
			if ( file ) {
				*file = i;
			}
			return len;
		}
	}
	fclose( f );
	return -1;
}

int FS_Read( void *buffer, int len, fileHandle_t f ) {
	if ( f <= 0 || f >= MAX_ORACLE_FILES || !openFiles[f] || len <= 0 ) {
		return 0;
	}
	return (int)fread( buffer, 1, (size_t)len, openFiles[f] );
}

int FS_Seek( fileHandle_t f, long offset, int origin ) {
	int whence = SEEK_SET;
	if ( f <= 0 || f >= MAX_ORACLE_FILES || !openFiles[f] ) {
		return -1;
	}
	if ( origin == FS_SEEK_CUR ) whence = SEEK_CUR;
	else if ( origin == FS_SEEK_END ) whence = SEEK_END;
	return fseek( openFiles[f], offset, whence );
}

int FS_FTell( fileHandle_t f ) {
	if ( f <= 0 || f >= MAX_ORACLE_FILES || !openFiles[f] ) {
		return -1;
	}
	return (int)ftell( openFiles[f] );
}

void FS_FCloseFile( fileHandle_t f ) {
	if ( f > 0 && f < MAX_ORACLE_FILES && openFiles[f] ) {
		fclose( openFiles[f] );
		openFiles[f] = NULL;
	}
}

void *Hunk_AllocateTempMemory( int size ) {
	return calloc( 1, size > 0 ? (size_t)size : 1u );
}

void Hunk_FreeTempMemory( void *buf ) {
	free( buf );
}

void *Z_Malloc( int size ) {
	return calloc( 1, size > 0 ? (size_t)size : 1u );
}

void Z_Free( void *block ) {
	free( block );
}

void Com_Printf( const char *format, ... ) { (void)format; }
void Com_DPrintf( const char *format, ... ) { (void)format; }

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

void Cmd_AddCommand( const char *cmd_name, xcommand_t function ) {
	(void)cmd_name;
	(void)function;
}

void Cmd_RemoveCommand( const char *cmd_name ) {
	(void)cmd_name;
}

int Cmd_Argc( void ) { return 0; }
char *Cmd_Argv( int arg ) { (void)arg; return ""; }
