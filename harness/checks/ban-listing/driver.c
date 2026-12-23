/*
 * Ban listing: what the operator's listbans prints (SV_ListBans_f in sv_ccmds.c). Built once with
 * -DIDT3_C_BANLISTING (the reference body) and once without (the product's, which asks rust/server
 * through idt3_rs_sv_ban_listing). check.py extracts the C region and names it REGION. Every
 * printed byte has to be equal.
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
typedef struct { int integer; } icvar_t;
static icvar_t running_ = { 1 };
static icvar_t *com_sv_running = &running_;
int printed;

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	printf( "| " );
	vprintf( fmt, ap );
	va_end( ap );
	printed++;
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

#include REGION

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}

int main( int argc, char **argv ) {
	static const int subnets[] = { 0, 1, 8, 16, 24, 32, 33, 64, 128, 129, -1, 2147483647, -2147483647 - 1 };
	int cases, c;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	cases = argc > 2 ? atoi( argv[2] ) : 100;
	for ( c = 0; c < cases; c++ ) {
		int i;
		int mix = next32() % 4;		// 0 mixed, 1 only bans, 2 only exceptions, 3 alternating
		serverBansCount = next32() % 6 == 0 ? ( next32() % 3 ? SERVER_MAXBANS : 0 ) : next32() % 12;
		running_.integer = next32() % 8 != 0;
		for ( i = 0; i < serverBansCount; i++ ) {
			netadr_t *a = &serverBans[i].ip;
			memset( a, 0, sizeof( *a ) );
			switch ( next32() % 5 ) {
			case 0: a->type = NA_LOOPBACK; break;
			case 1: a->type = NA_BOT; break;
			case 2: case 3:
				a->type = NA_IP;
				a->ip[0] = next32(); a->ip[1] = next32(); a->ip[2] = next32(); a->ip[3] = next32();
				if ( next32() % 4 == 0 ) a->port = next32();
				break;
			default:
				a->type = NA_IP6;
				for ( int k = 0; k < 16; k++ ) a->ip6[k] = next32() % 3 ? 0 : next32();
				if ( next32() % 4 == 0 ) a->port = next32();
			}
			serverBans[i].subnet = subnets[next32() % ( sizeof( subnets ) / sizeof( subnets[0] ) )];
			serverBans[i].isexception = mix == 1 ? 0 : mix == 2 ? 1 : mix == 3 ? i & 1 : next32() & 1;
		}
		printf( "case %d: running %d, %d entries\n", c, running_.integer, serverBansCount );
		SV_ListBans_f();
	}
	printf( "done\n" );
	return 0;
}
