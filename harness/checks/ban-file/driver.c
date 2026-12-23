/*
 * Ban file: what SV_RehashBans_f reads back from sv_banFile and what SV_WriteBans writes
 * (sv_ccmds.c). Built once with -DIDT3_C_BANFILE (the reference bodies) and once without (the
 * product's, which asks rust/server through idt3_rs_sv_ban_file_*). check.py extracts the C
 * region and names it REGION. Every printed byte has to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <arpa/inet.h>

typedef enum { qfalse, qtrue } qboolean;
typedef unsigned char byte;
typedef int fileHandle_t;
#define MAX_QPATH 64
#define SERVER_MAXBANS 1024
#define NET_ADDRSTRMAXLEN 48
typedef enum { NA_BAD = 0, NA_BOT, NA_LOOPBACK, NA_BROADCAST, NA_IP, NA_IP6, NA_MULTICAST6, NA_UNSPEC } netadrtype_t;
typedef struct {
	netadrtype_t type;
	byte ip[4];
	byte ip6[16];
	unsigned short port;
	unsigned long scope_id;
} netadr_t;
typedef struct { netadr_t ip; int subnet; qboolean isexception; } serverBan_t;
typedef struct { char *string; } cvar_t;

serverBan_t serverBans[SERVER_MAXBANS];
int serverBansCount = 0;
int hostFault;
static char banname_[32];
static cvar_t bancvar = { banname_ }, *sv_banFile = &bancvar;
static char file_[1 << 16];
static int fileLen_, fileOpen_;		// fileLen_ < 0: no such file
static int readPos_;
static char written_[1 << 17];
static int writtenLen_, writeOk_;

static void Com_sprintf( char *d, int n, const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( d, n, fmt, ap );
	va_end( ap );
}
static const char *FS_GetCurrentGameDir( void ) { return "baseoa"; }
static int FS_BaseDir_FOpenFileRead( const char *path, fileHandle_t *f ) {
	if ( strcmp( path, "baseoa/bans.dat" ) || fileLen_ < 0 ) { *f = 0; return -1; }
	*f = 1; readPos_ = 0; fileOpen_ = 1;
	return fileLen_;
}
static int FS_Read( void *buf, int len, fileHandle_t f ) {
	int n = len < fileLen_ - readPos_ ? len : fileLen_ - readPos_;
	memcpy( buf, file_ + readPos_, n );
	readPos_ += n;
	return n;
}
static void FS_FCloseFile( fileHandle_t f ) { fileOpen_ = 0; }
static fileHandle_t FS_BaseDir_FOpenFileWrite_HomeState( const char *path ) {
	writtenLen_ = 0;
	return writeOk_ && !strcmp( path, "baseoa/bans.dat" ) ? 2 : 0;
}
static int FS_Write( const void *buf, int len, fileHandle_t f ) {
	memcpy( written_ + writtenLen_, buf, len );
	writtenLen_ += len;
	return len;
}
static void *Z_Malloc( int n ) { return calloc( 1, n ); }
static void Z_Free( void *p ) { free( p ); }
static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
static qboolean NET_StringToAdr( const char *s, netadr_t *a, netadrtype_t family ) {
	char text[96];
	const char *colon;
	memset( a, 0, sizeof( *a ) );
	Q_strncpyz( text, s, sizeof( text ) );
	if ( !strcmp( s, "localhost" ) || !strcmp( s, "loopback" ) ) { a->type = NA_LOOPBACK; return qtrue; }
	if ( text[0] == '[' ) {
		char *end = strchr( text, ']' );
		if ( !end ) return qfalse;
		*end = 0;
		if ( end[1] == ':' ) a->port = (unsigned short)atoi( end + 2 );
		if ( inet_pton( AF_INET6, text + 1, a->ip6 ) != 1 ) return qfalse;
		a->type = NA_IP6;
		return qtrue;
	}
	colon = strchr( text, ':' );
	if ( colon && strchr( colon + 1, ':' ) ) {
		if ( inet_pton( AF_INET6, text, a->ip6 ) != 1 ) return qfalse;
		a->type = NA_IP6;
		return qtrue;
	}
	if ( colon ) { a->port = (unsigned short)atoi( colon + 1 ); text[colon - text] = 0; }
	if ( inet_pton( AF_INET, text, a->ip ) != 1 ) return qfalse;
	a->type = NA_IP;
	return qtrue;
}
static const char *NET_AdrToString( netadr_t a ) {
	static char s[NET_ADDRSTRMAXLEN];
	char t[64];
	if ( a.type == NA_LOOPBACK ) strcpy( s, "loopback" );
	else if ( a.type == NA_BOT ) strcpy( s, "bot" );
	else if ( a.type == NA_IP ) { inet_ntop( AF_INET, a.ip, t, sizeof( t ) ); if ( a.port ) snprintf( s, sizeof( s ), "%s:%d", t, a.port ); else strcpy( s, t ); }
	else if ( a.type == NA_IP6 ) { inet_ntop( AF_INET6, a.ip6, t, sizeof( t ) ); if ( a.port ) snprintf( s, sizeof( s ), "[%s]:%d", t, a.port ); else strcpy( s, t ); }
	else s[0] = 0;
	return s;
}

#include BANS_H
#include REGION

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
#define PICK( set ) ( set[next32() % ( sizeof( set ) / sizeof( set[0] ) )] )

static void put( const char *s ) {
	int n = strlen( s );
	if ( fileLen_ + n > (int)sizeof( file_ ) ) return;
	memcpy( file_ + fileLen_, s, n );
	fileLen_ += n;
}

static void show( const char *what, const char *s, int n ) {
	int i;
	printf( "%s %d: ", what, n );
	for ( i = 0; i < n; i++ ) {
		unsigned char c = s[i];
		if ( c >= 32 && c < 127 && c != '\\' ) putchar( c ); else printf( "\\%02x", c );
	}
	putchar( '\n' );
}

static void dump( void ) {
	int i;
	printf( "count %d\n", serverBansCount );
	for ( i = 0; i < serverBansCount; i++ )
		printf( "  [%d] %d %s/%d %d\n", i, serverBans[i].ip.type, NET_AdrToString( serverBans[i].ip ),
			serverBans[i].subnet, serverBans[i].isexception );
}

int main( int argc, char **argv ) {
	static const char *kinds[] = { "0", "0", "1", "1", "x", " ", "\t", "00", "10" };
	static const char *gaps[] = { " ", " ", " ", "", "  ", "\t", "0" };
	static const char *addresses[] = { "10.0.0.0", "10.1.2.3", "192.168.1.1", "192.168.1.1:27960",
		"127.0.0.1", "0.0.0.0", "255.255.255.255", "1.2.3.4", "::1", "fe80::1", "[fe80::1]:27960",
		"2001:db8::1", "2001:db8:ffff::1", "localhost", "loopback", "nonsense.host", "300.1.1.1", "",
		"1.2.3.4\n0", "a\0b" };
	static const char *seps[] = { " ", " ", " ", " ", "  ", "\t", "" };
	static const char *subnets[] = { "8", "16", "24", "32", "0", "1", "33", "-1", "64", "128", "129",
		"+12", " 7", "\t9", "x", "", "99999999999", "-2147483648", "12x", "--3", "- 4", "7\0 9" };
	static const char *ends[] = { "\n", "\n", "\n", "\n", "\r\n", "\n\n", "", " \n" };
	static const char *previous[] = { "9.9.9.9", "fe80::9", "localhost", "8.8.8.8:53" };
	int cases, c;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	cases = argc > 2 ? atoi( argv[2] ) : 100;
	for ( c = 0; c < cases; c++ ) {
		int i, lines;
		// a list from before the rehash: a line whose address does not read keeps its slot's entry
		for ( i = 0; i < SERVER_MAXBANS; i++ ) {
			NET_StringToAdr( previous[( i + c ) % 4], &serverBans[i].ip, NA_UNSPEC );
			serverBans[i].subnet = 100 + i;
			serverBans[i].isexception = i & 1;
		}
		serverBansCount = next32() % 5;
		strcpy( banname_, chance( 4 ) ? "" : chance( 3 ) ? "other.dat" : "bans.dat" );
		writeOk_ = !chance( 3 );
		fileLen_ = 0;
		if ( chance( 4 ) ) fileLen_ = -1;
		else if ( chance( 6 ) ) { file_[0] = '0'; file_[1] = ' '; file_[2] = '1'; fileLen_ = next32() % 4; }
		else if ( chance( 3 ) ) {
			lines = SERVER_MAXBANS - 2 + next32() % 6;
			for ( i = 0; i < lines; i++ ) { char t[32]; snprintf( t, sizeof( t ), "%d 10.%d.%d.0 24\n", i & 1, i >> 8, i & 255 ); put( t ); }
		} else {
			lines = next32() % 12;
			for ( i = 0; i < lines; i++ ) {
				const char *a = PICK( addresses ), *s = PICK( subnets );
				put( PICK( kinds ) ); put( PICK( gaps ) );
				if ( !strcmp( a, "a" ) ) {	// a zero byte in the address
					put( a ); file_[fileLen_++] = 0; put( "b" );
				} else put( a );
				put( PICK( seps ) );
				if ( !strcmp( s, "7" ) ) { put( "7" ); file_[fileLen_++] = 0; put( " 9" ); }
				else put( s );
				put( i == lines - 1 && chance( 30 ) ? "" : PICK( ends ) );
			}
		}
		if ( fileLen_ >= 0 ) show( "file", file_, fileLen_ ); else printf( "no file\n" );
		SV_RehashBans_f();
		if ( fileOpen_ ) printf( "file left open\n" );
		dump();
		SV_WriteBans();
		show( "written", written_, writtenLen_ );
	}
	printf( "done\n" );
	return 0;
}
