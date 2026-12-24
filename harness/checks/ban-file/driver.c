/*
 * Ban file: what SV_RehashBans_f reads back from sv_banFile and what SV_WriteBans writes after it
 * (the reference bodies under IDT3_C_BANFILE in sv_ccmds.c). This driver is the reference arm. For
 * every case it rehashes a seed list (so both arms start from the same slots, stale ones included),
 * then the case's file, prints what the reference left, and writes the stream the Rust arm reads
 * (drive.rs): the seeds and cases, and every address the host resolved (once each).
 *
 * usage: driver STREAM CASES      (writes STREAM, prints the expected console)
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

/* The stream: every byte of it is text, hex-coded where it can hold anything. */
static char *stream_;
static size_t used_, cap_;
static const char digits_[] = "0123456789abcdef";
static void put( const char *s, size_t n ) {
	if ( used_ + n + 1 > cap_ ) {
		cap_ = ( cap_ + n + 1 ) * 2;
		stream_ = realloc( stream_, cap_ );
	}
	memcpy( stream_ + used_, s, n );
	used_ += n;
}
static void putf( const char *fmt, ... ) {
	char buf[512];
	va_list ap;
	int n;
	va_start( ap, fmt );
	n = vsnprintf( buf, sizeof( buf ), fmt, ap );
	va_end( ap );
	put( buf, n );
}
static void hex( const unsigned char *p, size_t n ) {
	size_t i;
	for ( i = 0; i < n; i++ ) put( digits_ + ( p[i] >> 4 ), 1 ), put( digits_ + ( p[i] & 15 ), 1 );
}

static const char *NET_AdrToString_( netadr_t a );

/* Each distinct text the host resolves is written once: `res TEXT ok FAMILY BYTES16 ADDRESS-TEXT`
   or `res TEXT none`. Rust's resolver is that table. */
#define SEEN_SLOTS ( 1 << 16 )
static char *seen_[SEEN_SLOTS];
static int seenBefore( const char *s ) {
	unsigned h = 2166136261u;
	const char *p;
	for ( p = s; *p; p++ ) h = ( h ^ (unsigned char)*p ) * 16777619u;
	for ( h &= SEEN_SLOTS - 1;; h = ( h + 1 ) & ( SEEN_SLOTS - 1 ) ) {
		if ( !seen_[h] ) { seen_[h] = strdup( s ); return 0; }
		if ( !strcmp( seen_[h], s ) ) return 1;
	}
}

static qboolean NET_StringToAdr( const char *s, netadr_t *a, netadrtype_t family ) {
	char text[96];
	const char *colon;
	qboolean ok = qtrue;
	memset( a, 0, sizeof( *a ) );
	Q_strncpyz( text, s, sizeof( text ) );
	if ( !strcmp( s, "localhost" ) || !strcmp( s, "loopback" ) ) {
		a->type = NA_LOOPBACK;
	} else if ( text[0] == '[' ) {
		char *end = strchr( text, ']' );
		if ( !end ) ok = qfalse;
		else {
			*end = 0;
			if ( end[1] == ':' ) a->port = (unsigned short)atoi( end + 2 );
			if ( inet_pton( AF_INET6, text + 1, a->ip6 ) != 1 ) ok = qfalse;
			else a->type = NA_IP6;
		}
	} else if ( ( colon = strchr( text, ':' ) ) && strchr( colon + 1, ':' ) ) {
		if ( inet_pton( AF_INET6, text, a->ip6 ) != 1 ) ok = qfalse;
		else a->type = NA_IP6;
	} else {
		if ( colon ) { a->port = (unsigned short)atoi( colon + 1 ); text[colon - text] = 0; }
		if ( inet_pton( AF_INET, text, a->ip ) != 1 ) ok = qfalse;
		else a->type = NA_IP;
	}
	if ( !seenBefore( s ) ) {
		if ( !ok ) {
			putf( "res " ); hex( (const unsigned char *)s, strlen( s ) ); putf( " none\n" );
		} else {
			const char *family = a->type == NA_LOOPBACK ? "loopback" : a->type == NA_IP ? "v4" : "v6";
			const char *adr = NET_AdrToString_( *a );
			unsigned char bytes[16];
			memset( bytes, 0, sizeof( bytes ) );
			memcpy( bytes, a->type == NA_IP6 ? a->ip6 : a->ip, a->type == NA_IP6 ? 16 : a->type == NA_IP ? 4 : 0 );
			putf( "res " ); hex( (const unsigned char *)s, strlen( s ) );
			putf( " ok %s ", family ); hex( bytes, 16 );
			putf( " " ); hex( (const unsigned char *)adr, strlen( adr ) ); putf( "\n" );
		}
	}
	return ok;
}

/* The text of an address as the host spells it (the stub's NET_AdrToString): an address that did
   not read spells as "" (M2.4 D1). */
static const char *NET_AdrToString_( netadr_t a ) {
	static char s[NET_ADDRSTRMAXLEN];
	char t[64];
	if ( a.type == NA_LOOPBACK ) strcpy( s, "loopback" );
	else if ( a.type == NA_BOT ) strcpy( s, "bot" );
	else if ( a.type == NA_IP ) { inet_ntop( AF_INET, a.ip, t, sizeof( t ) ); if ( a.port ) snprintf( s, sizeof( s ), "%s:%d", t, a.port ); else strcpy( s, t ); }
	else if ( a.type == NA_IP6 ) { inet_ntop( AF_INET6, a.ip6, t, sizeof( t ) ); if ( a.port ) snprintf( s, sizeof( s ), "[%s]:%d", t, a.port ); else strcpy( s, t ); }
	else s[0] = 0;
	return s;
}
static const char *NET_AdrToString( netadr_t a ) { return NET_AdrToString_( a ); }

#include REGION

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
#define PICK( set ) ( set[next32() % ( sizeof( set ) / sizeof( set[0] ) )] )

static void put_file( const char *s ) {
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

/* The seeds: four lists, rotated by case, that the cases start from. Entries whose address does not
   read keep the slot's exception flag and subnet, so the seeds give every slot a distinct one. */
#define SEEDS 4
static char seed_[SEEDS][1 << 16];
static int seedLen_[SEEDS];
static int seedWritten_[SEEDS];
static void make_seed( int k ) {
	static const char *previous[] = { "9.9.9.9", "fe80::9", "localhost", "8.8.8.8:53" };
	int i;
	seedLen_[k] = 0;
	for ( i = 0; i < SERVER_MAXBANS; i++ ) {
		int n = snprintf( seed_[k] + seedLen_[k], sizeof( seed_[k] ) - seedLen_[k], "%d %s %d\n",
			i & 1, previous[( i + k ) % 4], 1 + i % 32 );
		seedLen_[k] += n;
	}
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
	const char *path = argc > 1 ? argv[1] : "file.stream";
	int cases, c, k;
	netadr_t probe;

	cases = argc > 2 ? atoi( argv[2] ) : 600;
	// the address the probe deletes (`bandel` names it; nothing in any case is that address)
	NET_StringToAdr( "203.0.113.250", &probe, NA_UNSPEC );
	for ( k = 0; k < SEEDS; k++ ) make_seed( k );
	for ( c = 0; c < cases; c++ ) {
		int lines, i;
		k = c % SEEDS;
		if ( !seedWritten_[k] ) {
			seedWritten_[k] = 1;
			putf( "seed %d ", k ); hex( (const unsigned char *)seed_[k], seedLen_[k] ); putf( "\n" );
		}
		// the seed: rehashed from its own file first, so the case starts from its slots
		strcpy( banname_, "bans.dat" );
		writeOk_ = 1;
		memcpy( file_, seed_[k], seedLen_[k] );
		fileLen_ = seedLen_[k];
		SV_RehashBans_f();

		// the case
		strcpy( banname_, chance( 4 ) ? "" : chance( 3 ) ? "other.dat" : "bans.dat" );
		writeOk_ = !chance( 3 );
		fileLen_ = 0;
		if ( chance( 4 ) ) fileLen_ = -1;
		else if ( chance( 6 ) ) { file_[0] = '0'; file_[1] = ' '; file_[2] = '1'; fileLen_ = next32() % 4; }
		else if ( chance( 3 ) ) {
			lines = SERVER_MAXBANS - 2 + next32() % 6;
			for ( i = 0; i < lines; i++ ) { char t[32]; snprintf( t, sizeof( t ), "%d 10.%d.%d.0 24\n", i & 1, i >> 8, i & 255 ); put_file( t ); }
		} else {
			lines = next32() % 12;
			for ( i = 0; i < lines; i++ ) {
				const char *a = PICK( addresses ), *s = PICK( subnets );
				put_file( PICK( kinds ) ); put_file( PICK( gaps ) );
				if ( !strcmp( a, "a" ) ) {	// a zero byte in the address
					put_file( a ); file_[fileLen_++] = 0; put_file( "b" );
				} else put_file( a );
				put_file( PICK( seps ) );
				if ( !strcmp( s, "7" ) ) { put_file( "7" ); file_[fileLen_++] = 0; put_file( " 9" ); }
				else put_file( s );
				put_file( i == lines - 1 && chance( 30 ) ? "" : PICK( ends ) );
			}
		}
		putf( "case %d seed %d writeok %d name ", c, k, writeOk_ );
		hex( (const unsigned char *)banname_, strlen( banname_ ) );
		putf( " present %d file ", fileLen_ >= 0 );
		if ( fileLen_ >= 0 ) hex( (const unsigned char *)file_, fileLen_ );
		putf( "\n" );

		if ( fileLen_ >= 0 ) show( "file", file_, fileLen_ ); else printf( "no file\n" );
		readPos_ = 0;
		SV_RehashBans_f();
		printf( "count %d\n", serverBansCount );
		SV_WriteBans();
		show( "written", written_, writtenLen_ );
	}
	printf( "done\n" );
	{
		FILE *f = fopen( path, "wb" );
		if ( !f ) { perror( path ); return 1; }
		fwrite( stream_, 1, used_, f );
		fclose( f );
	}
	return 0;
}
