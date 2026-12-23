/*
 * Ban list: what the operator's ban commands and a connecting address's check do
 * (SV_AddBanToList, SV_DelBanFromList in sv_ccmds.c, SV_IsBanned in sv_client.c).
 * Built once with -DIDT3_C_BANS (the reference bodies) and once without (the product's,
 * which asks rust/server through idt3_rs_sv_ban_*). check.py extracts the C regions and
 * names them in REGION, CLIENT and COMPARE. Every printed byte has to be equal.
 *
 * usage: driver FAULT SEQUENCES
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
typedef struct { netchan_t netchan; } client_t;

serverBan_t serverBans[SERVER_MAXBANS];
int serverBansCount = 0;
static struct { int integer; } running, *com_sv_running = &running;
int hostFault;
static char log_[1 << 20];
static char argv_[4][128];
static int argc_;
static client_t clients[4];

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
static void SV_WriteBans( void ) {}
static client_t *SV_GetPlayerByNum( void ) {
	const char *s = Cmd_Argv( 1 );
	int n;
	if ( !s[0] || ( s[0] != '-' && ( s[0] < '0' || s[0] > '9' ) ) ) return NULL;
	n = atoi( s );
	return n >= 0 && n < 4 && clients[n].netchan.remoteAddress.type ? &clients[n] : NULL;
}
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

#include COMPARE
#include BANS_H
#include REGION
#include CLIENT

static const char *masks_[] = { "", "", "", "/0", "/1", "/7", "/8", "/9", "/15", "/16", "/17", "/24", "/25",
"/31", "/32", "/33", "/-1", "/99", "/64", "/128", "/129", "/x" };

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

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

static void dump( void ) {
	int i;
	for ( i = 0; i < serverBansCount; i++ )
		Com_Printf( "  [%d] %s/%d %d\n", i, NET_AdrToString( serverBans[i].ip ), serverBans[i].subnet, serverBans[i].isexception );
}

int main( int argc, char **argv ) {
	static const char *addresses[] = { "10.0.0.0", "10.0.0.1", "10.1.0.0", "10.1.2.3", "10.128.0.0", "10.255.255.255",
		"192.168.1.1", "192.168.1.1:27960", "127.0.0.1", "0.0.0.0", "255.255.255.255", "1.2.3.4",
		"::1", "fe80::1", "fe80::2", "[fe80::1]:27960", "2001:db8::1", "2001:db8:ffff::1", "2001:db9::1",
		"nonsense.host", "300.1.1.1", "", "loopback.x:" };
	static const char *numbers[] = { "0", "1", "2", "3", "4", "-1", "5", "9", "x", "1000" };
	static const char *names[] = { "banaddr", "exceptaddr", "bandel", "exceptdel" };
	int sequences, s, step;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	sequences = argc > 2 ? atoi( argv[2] ) : 100;
	for ( s = 0; s < sequences; s++ ) {
		int i;
		serverBansCount = 0;
		memset( serverBans, 0, sizeof( serverBans ) );
		memset( clients, 0, sizeof( clients ) );
		clients[0].netchan.remoteAddress.type = NA_IP;
		NET_StringToAdr( pick( addresses, 12 ), &clients[0].netchan.remoteAddress, NA_UNSPEC );
		clients[1].netchan.remoteAddress.type = NA_IP6;
		NET_StringToAdr( "fe80::1", &clients[1].netchan.remoteAddress, NA_UNSPEC );
		clients[2].netchan.remoteAddress.type = NA_LOOPBACK;
		clients[3].netchan.remoteAddress.type = NA_BOT;
		for ( step = 0; step < 40; step++ ) {
			const char *name = names[next32() % 4];
			int add = name[0] == 'b' ? name[3] == 'a' : name[3] == 'p' ? 2 : 0;
			running.integer = !chance( 3 );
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
			(void)add;
			if ( !strcmp( name, "banaddr" ) ) SV_AddBanToList( qfalse );
			else if ( !strcmp( name, "exceptaddr" ) ) SV_AddBanToList( qtrue );
			else if ( !strcmp( name, "bandel" ) ) SV_DelBanFromList( qfalse );
			else SV_DelBanFromList( qtrue );
			printf( "%d.%d %s %s %s:\n%s", s, step, name, argc_ > 1 ? argv_[1] : "-", argc_ > 2 ? argv_[2] : "-", log_ );
			log_[0] = 0;
			dump();
			for ( i = 0; i < 6; i++ ) {
				netadr_t from;
				NET_StringToAdr( pick( addresses, 19 ), &from, NA_UNSPEC );
				if ( chance( 5 ) ) from.type = NA_LOOPBACK;
				Com_Printf( "  %s -> %d\n", NET_AdrToString( from ), SV_IsBanned( &from, qfalse ) );
			}
			printf( "%s", log_ );
		}
	}
	printf( "done\n" );
	return 0;
}
