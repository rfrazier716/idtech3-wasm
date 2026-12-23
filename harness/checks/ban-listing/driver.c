/*
 * Ban listing: what the operator's listbans prints (SV_ListBans_f in sv_ccmds.c, the reference body
 * kept under IDT3_C_BANLISTING). This driver is the reference arm. It generates lists the way the
 * ban file holds them (`kind address subnet` lines), seeds serverBans from those lines through
 * NET_StringToAdr, prints what SV_ListBans_f prints, and writes the stream the Rust arm reads
 * (drive.rs): each case's ban-file text, and every address the host resolved (once each).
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

serverBan_t serverBans[SERVER_MAXBANS];
int serverBansCount = 0;
typedef struct { int integer; } icvar_t;
static icvar_t running_ = { 1 };
static icvar_t *com_sv_running = &running_;

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	printf( "| " );
	vprintf( fmt, ap );
	va_end( ap );
}
static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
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
	char buf[256];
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

/* Each distinct text the host resolves is written once: `res TEXT ok FAMILY BYTES16 ADDRESS-TEXT`
   or `res TEXT none`. Rust's resolver is that table. */
#define SEEN_SLOTS ( 1 << 20 )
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
			const char *adr = NET_AdrToString( *a );
			putf( "res " ); hex( (const unsigned char *)s, strlen( s ) );
			putf( " ok %s ", family );
			{
				unsigned char bytes[16];
				memset( bytes, 0, sizeof( bytes ) );
				memcpy( bytes, a->type == NA_IP6 ? a->ip6 : a->ip, a->type == NA_IP6 ? 16 : a->type == NA_IP ? 4 : 0 );
				hex( bytes, 16 );
			}
			putf( " " ); hex( (const unsigned char *)adr, strlen( adr ) ); putf( "\n" );
		}
	}
	return ok;
}

#include REGION

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}

/* Ban-file text of one entry, and the list it seeds: valid subnets for each kind, so reading the
   text back changes nothing (a read repairs a subnet outside its family's range). */
static char file_[1 << 17];
static int fileLen_;
static void fileLine( int kind, const char *text, int subnet ) {
	int n = snprintf( file_ + fileLen_, sizeof( file_ ) - fileLen_, "%d %s %d\n", kind, text, subnet );
	fileLen_ += n;
}

int main( int argc, char **argv ) {
	static const int loopbackSubnets[] = { 0, 1, 8, 16, 24, 32, 33, 64, 128, 129, -1, 2147483647, -2147483647 - 1 };
	static const int v4Subnets[] = { 1, 8, 16, 24, 31, 32 };
	static const int v6Subnets[] = { 1, 48, 64, 96, 127, 128 };
	const char *path = argc > 1 ? argv[1] : "listing.stream";
	int cases, c;

	cases = argc > 2 ? atoi( argv[2] ) : 600;
	for ( c = 0; c < cases; c++ ) {
		int i, mix, count, running;
		mix = next32() % 4;		// 0 mixed, 1 only bans, 2 only exceptions, 3 alternating
		count = next32() % 6 == 0 ? ( next32() % 3 ? SERVER_MAXBANS : 0 ) : next32() % 12;
		running = next32() % 8 != 0;
		fileLen_ = 0;
		for ( i = 0; i < count; i++ ) {
			char text[128];
			int kind = mix == 1 ? 0 : mix == 2 ? 1 : mix == 3 ? i & 1 : next32() & 1;
			int subnet;
			switch ( next32() % 4 ) {
			case 0:
				strcpy( text, "loopback" );
				subnet = loopbackSubnets[next32() % ( sizeof( loopbackSubnets ) / sizeof( loopbackSubnets[0] ) )];
				break;
			case 1: case 2: {
				unsigned char b[4];
				int port = next32() % 4 == 0 ? next32() % 65536 : 0;
				b[0] = next32(); b[1] = next32(); b[2] = next32(); b[3] = next32();
				inet_ntop( AF_INET, b, text, sizeof( text ) );
				if ( port ) snprintf( text + strlen( text ), sizeof( text ) - strlen( text ), ":%d", port );
				subnet = v4Subnets[next32() % ( sizeof( v4Subnets ) / sizeof( v4Subnets[0] ) )];
				break;
			}
			default: {
				unsigned char b[16];
				int k, port = next32() % 4 == 0 ? next32() % 65536 : 0;
				char t[64];
				for ( k = 0; k < 16; k++ ) b[k] = next32() % 3 ? 0 : next32();
				inet_ntop( AF_INET6, b, t, sizeof( t ) );
				if ( port ) snprintf( text, sizeof( text ), "[%s]:%d", t, port ); else strcpy( text, t );
				subnet = v6Subnets[next32() % ( sizeof( v6Subnets ) / sizeof( v6Subnets[0] ) )];
			}
			}
			fileLine( kind, text, subnet );
		}
		putf( "case %d running %d entries %d\n", c, running, count );
		putf( "file " );
		hex( (const unsigned char *)file_, fileLen_ );
		putf( "\n" );
		// seed serverBans as a read of the file does (reference: NET_StringToAdr per line)
		{
			const char *p = file_;
			for ( i = 0; i < count; i++ ) {
				char text[128];
				int kind, subnet, n;
				sscanf( p, "%d %127s %d%n", &kind, text, &subnet, &n );
				p += n + 1;
				NET_StringToAdr( text, &serverBans[i].ip, NA_UNSPEC );
				serverBans[i].subnet = subnet;
				serverBans[i].isexception = kind != 0;
			}
			serverBansCount = count;
		}
		running_.integer = running;
		printf( "case %d: running %d, %d entries\n", c, running_.integer, serverBansCount );
		SV_ListBans_f();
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
