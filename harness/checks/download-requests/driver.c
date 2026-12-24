/*
 * Download requests: the first SV_WriteDownloadToClient call for a name a
 * client asked for. Built around the reference body (the IDT3_C_DOWNLOADS
 * body of sv_client.c, extracted by check.py; IMPL names the file to
 * include), with stand-ins for the filesystem (a name containing "exists"
 * is a 3000-byte file that reads forever), the message writers and the
 * console. It generates the cases, writes each one to the stream the Rust
 * arm (drive.rs, over rust/server's download round) reads, and prints the
 * return, the client fields it leaves and every console/message call.
 * Every printed line has to be equal.
 *
 * usage: driver STREAM CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>

typedef enum { qfalse, qtrue } qboolean;
typedef int fileHandle_t;
typedef struct { int unused; } msg_t;
#define MAX_QPATH 64
#define MAX_STRING_CHARS 1024
#define MAX_STRING_TOKENS 1024
#define BIG_INFO_STRING 8192
#define MAX_DOWNLOAD_WINDOW 48
#define MAX_DOWNLOAD_BLKSIZE 1024
#define BASEGAME "baseq3"
#define BASETA "missionpack"
#define NUM_ID_PAKS 9
#define NUM_TA_PAKS 4
#define DLF_ENABLE 1
#define DLF_NO_UDP 4
#define svc_download 6

typedef struct {
	char name[32];
	fileHandle_t download;
	char downloadName[MAX_QPATH];
	int downloadSize, downloadCount, downloadClientBlock, downloadCurrentBlock, downloadXmitBlock;
	unsigned char *downloadBlocks[MAX_DOWNLOAD_WINDOW];
	int downloadBlockSize[MAX_DOWNLOAD_WINDOW];
	qboolean downloadEOF;
	int downloadSendTime;
} client_t;

static client_t clients[4];
static struct { int time; client_t *clients; } svs = { 0, clients };
static struct { int integer; } allowCvar, pureCvar, *sv_allowDownload = &allowCvar, *sv_pure = &pureCvar;

static char referenced[8192];
static char log_[16384];
static int cmd_argc;
static char *cmd_argv[MAX_STRING_TOKENS];
static char cmd_tokenized[BIG_INFO_STRING + MAX_STRING_TOKENS];
static int opened, closed;

static void logf_( const char *fmt, ... ) {
	va_list ap;
	size_t n = strlen( log_ );
	va_start( ap, fmt );
	vsnprintf( log_ + n, sizeof( log_ ) - n, fmt, ap );
	va_end( ap );
}
static void Com_Printf( const char *fmt, ... ) {
	char buf[4096];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( buf, sizeof( buf ), fmt, ap );
	va_end( ap );
	logf_( "print[%s]\n", buf );
}
static void Com_DPrintf( const char *fmt, ... ) { }
static void MSG_WriteByte( void *m, int v ) { logf_( "byte %d\n", v ); }
static void MSG_WriteShort( void *m, int v ) { logf_( "short %d\n", v ); }
static void MSG_WriteLong( void *m, int v ) { logf_( "long %d\n", v ); }
static void MSG_WriteString( void *m, const char *s ) {
	/* MSG_WriteString portable-izes on the wire (bytes above 127 and '%'
	 * become '.'); the log shows what the wire carries. */
	char buf[4096];
	size_t i;
	for ( i = 0; s[i] && i < sizeof( buf ) - 1; i++ )
		buf[i] = (unsigned char)s[i] > 127 || s[i] == '%' ? '.' : s[i];
	buf[i] = 0;
	logf_( "string[%s]\n", buf );
}
static void MSG_WriteData( void *m, const void *d, int n ) { logf_( "data %d\n", n ); }
static void *Z_Malloc( int n ) { return calloc( 1, n ); }
static const char *FS_ReferencedPakNames( void ) { return referenced; }
static int FS_BaseDir_FOpenFileRead( const char *name, fileHandle_t *f ) {
	opened++;
	if ( !strstr( name, "exists" ) ) { *f = 0; return -1; }
	*f = 5;
	return 3000;
}
static void FS_FCloseFile( fileHandle_t f ) { closed++; }
static int FS_Read( void *buf, int n, fileHandle_t f ) { memset( buf, 7, n ); return n; }

static int Q_stricmp( const char *a, const char *b ) {
	for ( ; *a && *b; a++, b++ ) if ( tolower( (unsigned char)*a ) != tolower( (unsigned char)*b ) ) break;
	return tolower( (unsigned char)*a ) - tolower( (unsigned char)*b );
}
static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
static int Com_sprintf( char *d, int size, const char *fmt, ... ) {
	va_list ap;
	int n;
	va_start( ap, fmt );
	n = vsnprintf( d, size, fmt, ap );
	va_end( ap );
	return n;
}
static const char *va( const char *fmt, ... ) {
	static char buf[8][1024];
	static int i;
	va_list ap;
	char *b = buf[i++ & 7];
	va_start( ap, fmt );
	vsnprintf( b, 1024, fmt, ap );
	va_end( ap );
	return b;
}
static qboolean FS_FilenameCompare( const char *s1, const char *s2 ) {
	int c1, c2;
	do {
		c1 = *s1++;
		c2 = *s2++;
		if ( c1 >= 'a' && c1 <= 'z' ) c1 -= ( 'a' - 'A' );
		if ( c2 >= 'a' && c2 <= 'z' ) c2 -= ( 'a' - 'A' );
		if ( c1 == '\\' || c1 == ':' ) c1 = '/';
		if ( c2 == '\\' || c2 == ':' ) c2 = '/';
		if ( c1 != c2 ) return qtrue;
	} while ( c1 );
	return qfalse;
}
static qboolean FS_idPak( char *pak, char *base, int numPaks ) {
	int i;
	for ( i = 0; i < NUM_ID_PAKS; i++ ) {
		if ( !FS_FilenameCompare( pak, va( "%s/pak%d", base, i ) ) ) break;
	}
	return i < numPaks ? qtrue : qfalse;
}

/* Cmd_TokenizeString2 of cmd.c, with quotes ignored, verbatim */
static int Cmd_Argc( void ) { return cmd_argc; }
static char *Cmd_Argv( int i ) { return i >= 0 && i < cmd_argc ? cmd_argv[i] : (char *)""; }
static void Cmd_TokenizeStringIgnoreQuotes( const char *text_in ) {
	const char *text;
	char *textOut;
	cmd_argc = 0;
	if ( !text_in ) return;
	text = text_in;
	textOut = cmd_tokenized;
	while ( 1 ) {
		if ( cmd_argc == MAX_STRING_TOKENS ) return;
		while ( 1 ) {
			while ( *text && *text <= ' ' ) text++;
			if ( !*text ) return;
			if ( text[0] == '/' && text[1] == '/' ) return;
			if ( text[0] == '/' && text[1] == '*' ) {
				while ( *text && ( text[0] != '*' || text[1] != '/' ) ) text++;
				if ( !*text ) return;
				text += 2;
			} else {
				break;
			}
		}
		cmd_argv[cmd_argc] = textOut;
		cmd_argc++;
		while ( *text > ' ' ) {
			if ( text[0] == '/' && text[1] == '/' ) break;
			if ( text[0] == '/' && text[1] == '*' ) break;
			*textOut++ = *text++;
		}
		*textOut++ = 0;
		if ( !*text ) return;
	}
}

#include IMPL

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static void make_case( char *name, size_t size ) {
	static const char *dirs[] = { "baseq3", "BASEQ3", "baseq3\\", "missionpack", "MissionPack", "other", "baseq3:" };
	static const char *stems[] = { "pak0", "pak3", "pak8", "pak9", "pak4", "PAK1", "map-exists", "mapfoo", "exists", "x/y" };
	static const char *exts[] = { ".pk3", ".pk3", ".pk3", ".PK3", ".Pk3", ".zip", "", ".pk3.txt", "." };
	static const char *seps[] = { " ", "  ", "\n", " /* c */ ", " /*c*/", "\t" };
	char list[8192] = "", tokens[8][128];
	int count = (int)( next32() % 8 ), i;

	for ( i = 0; i < count; i++ ) {
		const char *dir = pick( dirs, 7 );
		snprintf( tokens[i], sizeof( tokens[i] ), "%s%s%s", dir, dir[strlen( dir ) - 1] == '\\' ? "" : "/", pick( stems, 10 ) );
		strcat( list, tokens[i] );
		if ( chance( 4 ) ) strcat( list, "//junk" );
		strcat( list, pick( seps, 6 ) );
		if ( chance( 3 ) ) strcat( list, "// rest hidden " );
	}
	if ( chance( 4 ) ) {
		int n = 1020 + (int)( next32() % 10 );
		for ( i = 0; i < n; i++ ) strcat( list, "z/z " );
		strcat( list, "baseq3/exists" );
	}
	strcpy( referenced, list );

	if ( count && chance( 70 ) ) {
		snprintf( name, size, "%s%s", tokens[next32() % count], pick( exts, 9 ) );
	} else {
		const char *dir = pick( dirs, 7 );
		snprintf( name, size, "%s%s%s%s", dir, dir[strlen( dir ) - 1] == '\\' ? "" : "/", pick( stems, 10 ), pick( exts, 9 ) );
	}
	if ( chance( 10 ) ) strcat( name, "\xe9" );
}

static void put_hex( FILE *stream, const char *text ) {
	if ( !*text ) {
		fputs( "-", stream );
		return;
	}
	for ( ; *text; text++ ) fprintf( stream, "%02x", (unsigned char)*text );
}

int main( int argc, char **argv ) {
	int cases, i;
	FILE *stream = fopen( argv[1], "w" );

	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( i = 0; i < cases; i++ ) {
		client_t *cl = &clients[1];
		char name[200];
		static const int flags[] = { 0, 1, 1, 1, 1, 2, 3, 4, 5, 7, 8, 9 };
		int ret;

		make_case( name, sizeof( name ) );
		memset( cl, 0, sizeof( *cl ) );
		strcpy( cl->name, "player" );
		Q_strncpyz( cl->downloadName, name, sizeof( cl->downloadName ) );
		sv_allowDownload->integer = flags[next32() % 12];
		sv_pure->integer = chance( 50 );
		svs.time = 5000;
		fprintf( stream, "case %d %d ", sv_allowDownload->integer, sv_pure->integer );
		put_hex( stream, name );
		fputc( ' ', stream );
		put_hex( stream, referenced );
		fputc( '\n', stream );
		opened = closed = 0;
		log_[0] = 0;
		ret = SV_WriteDownloadToClient( cl, NULL );
		printf( "%d: name[%s] allow=%d pure=%d ret=%d left[%s] handle=%d size=%d count=%d opened=%d closed=%d cur=%d eof=%d\n%s", i,
			name, sv_allowDownload->integer, sv_pure->integer, ret, cl->downloadName, cl->download,
			cl->downloadSize, cl->downloadCount, opened, closed, cl->downloadCurrentBlock, cl->downloadEOF, log_ );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
