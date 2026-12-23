/*
 * Ban list: what the operator's ban commands do (SV_AddBanToList and SV_DelBanFromList in
 * sv_ccmds.c, with the reference arms under IDT3_C_BANS and the seat lookup SV_GetPlayerByNum under
 * IDT3_C_SEATS). This driver is the reference arm. It generates sessions of commands over four seats,
 * runs them, prints what each command prints and the list after it (in the listbans layout), and writes
 * the stream the Rust arm reads (drive.rs): the seats, each command, and every address the host
 * resolved (once each).
 *
 * usage: driver STREAM SEQUENCES      (writes STREAM, prints the expected console)
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <arpa/inet.h>

typedef enum { qfalse, qtrue } qboolean;
typedef unsigned char byte;
#define ARRAY_LEN( x ) ( sizeof( x ) / sizeof( ( x )[0] ) )
#define SERVER_MAXBANS 1024
#define MAX_CLIENTS 64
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
typedef struct { netadr_t remoteAddress; } netchan_t;
typedef struct { int state; netchan_t netchan; } client_t;

serverBan_t serverBans[SERVER_MAXBANS];
int serverBansCount = 0;
static struct { int integer; } running_ = { 1 }, *com_sv_running = &running_;
static struct { int integer; } maxclients_ = { 4 }, *sv_maxclients = &maxclients_;
static struct { client_t clients[MAX_CLIENTS]; } svs;

static char log_[1 << 20];
static char argv_[4][128];
static int argc_;

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	size_t n = strlen( log_ );
	va_start( ap, fmt );
	vsnprintf( log_ + n, sizeof( log_ ) - n, fmt, ap );
	va_end( ap );
}
static int Cmd_Argc( void ) { return argc_; }
static char *Cmd_Argv( int i ) { return i < argc_ ? argv_[i] : ""; }
static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
static void SV_WriteBans( void ) {}	// the file is the ban-file check's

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

/* Each distinct text the host resolves is written once: `res TEXT ok FAMILY BYTES16 ADDRESS-TEXT`
   or `res TEXT none`. Rust's resolver is that table. */
#define SEEN_SLOTS ( 1 << 18 )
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

/* The reference regions, extracted by check.py: the seat lookup, net_ip's NET_CompareBaseAdrMask, and
   the ban commands. */
#include SEATS
#include COMPARE
#include REGION

/* The list as listbans lays it out (`Ban #n: address/subnet`, then the exceptions), which is what
   both arms print after each command. */
static void dump( void ) {
	int kind, n, i;
	for ( kind = 0; kind < 2; kind++ ) {
		for ( i = 0, n = 0; i < serverBansCount; i++ ) {
			if ( serverBans[i].isexception != kind ) continue;
			n++;
			printf( "%s #%d: %s/%d\n", kind ? "Except" : "Ban", n, NET_AdrToString( serverBans[i].ip ), serverBans[i].subnet );
		}
	}
}

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static const char *masks_[] = { "", "", "", "/0", "/1", "/7", "/8", "/9", "/15", "/16", "/17", "/24", "/25",
"/31", "/32", "/33", "/-1", "/99", "/64", "/128", "/129", "/x" };

static const char *maskarg( void ) {
	const char *m = pick( masks_, 22 );
	return m[0] ? m + 1 : "";
}

static void setargs( int n, ... ) {
	va_list ap;
	int i;
	va_start( ap, n );
	for ( i = 0; i < n; i++ ) strcpy( argv_[i], va_arg( ap, const char * ) );
	va_end( ap );
	argc_ = n;
}

int main( int argc, char **argv ) {
	static const char *addresses[] = { "10.0.0.0", "10.0.0.1", "10.1.0.0", "10.1.2.3", "10.128.0.0", "10.255.255.255",
		"192.168.1.1", "192.168.1.1:27960", "127.0.0.1", "0.0.0.0", "255.255.255.255", "1.2.3.4",
		"::1", "fe80::1", "fe80::2", "[fe80::1]:27960", "2001:db8::1", "2001:db8:ffff::1", "2001:db9::1",
		"nonsense.host", "300.1.1.1", "", "loopback.x:" };
	static const char *numbers[] = { "0", "1", "2", "3", "4", "-1", "5", "9", "x", "1000" };
	static const char *names[] = { "banaddr", "exceptaddr", "bandel", "exceptdel" };
	const char *path = argc > 1 ? argv[1] : "ban-list.stream";
	int sequences, s, step;

	sequences = argc > 2 ? atoi( argv[2] ) : 100;
	for ( s = 0; s < sequences; s++ ) {
		int i;
		serverBansCount = 0;
		memset( serverBans, 0, sizeof( serverBans ) );
		memset( svs.clients, 0, sizeof( svs.clients ) );
		svs.clients[0].netchan.remoteAddress.type = NA_IP;
		NET_StringToAdr( pick( addresses, 12 ), &svs.clients[0].netchan.remoteAddress, NA_UNSPEC );
		svs.clients[1].netchan.remoteAddress.type = NA_IP6;
		NET_StringToAdr( "fe80::1", &svs.clients[1].netchan.remoteAddress, NA_UNSPEC );
		svs.clients[2].netchan.remoteAddress.type = NA_LOOPBACK;
		svs.clients[3].netchan.remoteAddress.type = NA_BOT;
		for ( i = 0; i < 4; i++ ) svs.clients[i].state = 4;
		if ( chance( 25 ) ) svs.clients[1].state = 0;	// a free seat
		putf( "sequence %d\n", s );
		for ( i = 0; i < 4; i++ ) {
			const netadr_t *a = &svs.clients[i].netchan.remoteAddress;
			const char *family = a->type == NA_LOOPBACK ? "loopback" : a->type == NA_IP ? "v4" : a->type == NA_IP6 ? "v6" : "other";
			const char *text = NET_AdrToString( *a );
			unsigned char bytes[16];
			memset( bytes, 0, sizeof( bytes ) );
			memcpy( bytes, a->type == NA_IP6 ? a->ip6 : a->ip, a->type == NA_IP6 ? 16 : a->type == NA_IP ? 4 : 0 );
			putf( "seat %d %d %s ", i, svs.clients[i].state != 0, family ); hex( bytes, 16 );
			putf( " " ); hex( (const unsigned char *)text, strlen( text ) ); putf( "\n" );
		}
		for ( step = 0; step < 40; step++ ) {
			char typed1[128], typed2[128];
			const char *name = names[next32() % 4];
			running_.integer = !chance( 3 );
			log_[0] = 0;
			if ( chance( 60 ) ) {
				char text[160];
				snprintf( text, sizeof( text ), "%s%s", pick( addresses, 23 ), pick( masks_, 22 ) );
				if ( chance( 5 ) ) setargs( 1, name );
				else setargs( 2, name, text );
			} else if ( chance( 50 ) ) {
				if ( chance( 50 ) ) setargs( 3, name, pick( numbers, 10 ), maskarg() );
				else setargs( 2, name, pick( numbers, 10 ) );
			} else {
				setargs( 3, name, pick( numbers, 10 ), maskarg() );
			}
			putf( "step %d %d %s %d %d", s, step, name, running_.integer, argc_ );
			for ( i = 0; i < argc_; i++ ) { putf( " " ); hex( (const unsigned char *)argv_[i], strlen( argv_[i] ) ); }
			putf( "\n" );
			// the header shows what was typed: the reference cuts the slash out of Cmd_Argv(1) in place
			strcpy( typed1, argc_ > 1 ? argv_[1] : "-" );
			strcpy( typed2, argc_ > 2 ? argv_[2] : "-" );
			if ( !strcmp( name, "banaddr" ) ) SV_AddBanToList( qfalse );
			else if ( !strcmp( name, "exceptaddr" ) ) SV_AddBanToList( qtrue );
			else if ( !strcmp( name, "bandel" ) ) SV_DelBanFromList( qfalse );
			else SV_DelBanFromList( qtrue );
			printf( "%d.%d %s %s %s:\n%s", s, step, name, typed1, typed2, log_ );
			dump();
		}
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
