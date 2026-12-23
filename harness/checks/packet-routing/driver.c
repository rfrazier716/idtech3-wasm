/*
 * Packet routing: where a datagram arriving at the server goes (SV_PacketEvent and
 * SV_ConnectionlessPacket in sv_main.c). Built once with -DIDT3_C_ROUTE (the reference bodies)
 * and once without (the product's, which asks rust/server through idt3_rs_sv_route and
 * idt3_rs_sv_question). check.py extracts the C region and names it REGION. Every printed line
 * (handler reached, console text, seat ports after the call) has to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

typedef enum { qfalse, qtrue } qboolean;
typedef unsigned char byte;
#define MAX_CLIENTS 64
#define MAX_MSGLEN 64
typedef enum { NA_BAD = 0, NA_BOT, NA_LOOPBACK, NA_BROADCAST, NA_IP, NA_IP6, NA_MULTICAST6, NA_UNSPEC } netadrtype_t;
typedef struct {
	netadrtype_t type;
	byte ip[4];
	byte ip6[16];
	unsigned short port;
	unsigned long scope_id;
} netadr_t;
typedef struct { qboolean oob; int readcount, bit, cursize, maxsize; byte *data; } msg_t;
typedef enum { CS_FREE, CS_ZOMBIE, CS_CONNECTED, CS_PRIMED, CS_ACTIVE } clientState_t;
typedef struct { netadr_t remoteAddress; int qport; } netchan_t;
typedef struct { clientState_t state; netchan_t netchan; int lastPacketTime; } client_t;
typedef struct { client_t clients[MAX_CLIENTS]; int time; } serverStatic_t;
typedef struct { int integer; } cvar_t;
typedef struct {
	int				kind;
	unsigned char	address[16];
	int				port;
	unsigned int	scope;
} idt3_sv_peer_t;

serverStatic_t svs;
static cvar_t maxclients_ = { 8 };
static cvar_t *sv_maxclients = &maxclients_;
int hostFault;
static int netchanOk;

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	printf( "| " );
	vprintf( fmt, ap );
	va_end( ap );
}
#define Com_DPrintf Com_Printf
static void Com_Memset( void *d, int c, size_t n ) { memset( d, c, n ); }
static void Com_Memcpy( void *d, const void *s, size_t n ) { memcpy( d, s, n ); }

static int Q_strncmp( const char *s1, const char *s2, int n ) {
	int c1, c2;
	do {
		c1 = *s1++; c2 = *s2++;
		if ( !n-- ) return 0;
		if ( c1 != c2 ) return c1 < c2 ? -1 : 1;
	} while ( c1 );
	return 0;
}
static int Q_stricmp( const char *s1, const char *s2 ) {
	int c1, c2;
	if ( !s1 || !s2 ) return -1;
	do {
		c1 = *s1++; c2 = *s2++;
		if ( c1 != c2 ) {
			if ( c1 >= 'a' && c1 <= 'z' ) c1 -= 'a' - 'A';
			if ( c2 >= 'a' && c2 <= 'z' ) c2 -= 'a' - 'A';
			if ( c1 != c2 ) return c1 < c2 ? -1 : 1;
		}
	} while ( c1 );
	return 0;
}

/* The message reads, OOB: bytes, little endian; past cursize reads -1 (msg.c). */
static void MSG_BeginReadingOOB( msg_t *m ) { m->readcount = 0; m->bit = 0; m->oob = qtrue; }
static int MSG_ReadLong( msg_t *m ) {
	int c = m->data[m->readcount] | m->data[m->readcount + 1] << 8 | m->data[m->readcount + 2] << 16 | m->data[m->readcount + 3] << 24;
	m->readcount += 4;
	return m->readcount > m->cursize ? -1 : c;
}
static int MSG_ReadShort( msg_t *m ) {
	int c = (short)( m->data[m->readcount] | m->data[m->readcount + 1] << 8 );
	m->readcount += 2;
	return m->readcount > m->cursize ? -1 : c;
}
static char *MSG_ReadStringLine( msg_t *m ) {
	static char s[1024];
	int l = 0;
	while ( m->readcount < m->cursize && l < (int)sizeof( s ) - 1 ) {
		int c = m->data[m->readcount++];
		if ( c == 0 || c == '\n' ) break;
		s[l++] = c;
	}
	s[l] = 0;
	return s;
}
static void Huff_Decompress( msg_t *m, int offset ) { printf( "huffman past %d\n", offset ); }

static char argv0[1024];
static void Cmd_TokenizeString( const char *s ) {
	int l = 0;
	while ( *s == ' ' ) s++;
	while ( *s && *s != ' ' && l < 1023 ) argv0[l++] = *s++;
	argv0[l] = 0;
}
static char *Cmd_Argv( int n ) { return argv0; }

static const char *NET_AdrToString( netadr_t a ) {
	static char s[64];
	if ( a.type == NA_LOOPBACK ) strcpy( s, "loopback" );
	else if ( a.type == NA_IP ) snprintf( s, sizeof( s ), "%d.%d.%d.%d:%d", a.ip[0], a.ip[1], a.ip[2], a.ip[3], a.port );
	else if ( a.type == NA_IP6 ) snprintf( s, sizeof( s ), "[%02x%02x..%02x]:%d", a.ip6[0], a.ip6[1], a.ip6[15], a.port );
	else snprintf( s, sizeof( s ), "kind%d", a.type );
	return s;
}
/* NET_CompareBaseAdr from net_ip.c (netmask -1). */
static qboolean NET_CompareBaseAdr( netadr_t a, netadr_t b ) {
	if ( a.type != b.type ) return qfalse;
	if ( a.type == NA_LOOPBACK ) return qtrue;
	if ( a.type == NA_IP ) return !memcmp( a.ip, b.ip, 4 );
	if ( a.type == NA_IP6 ) return !memcmp( a.ip6, b.ip6, 16 );
	Com_Printf( "NET_CompareBaseAdr: bad address type\n" );
	return qfalse;
}
/* SV_Peer from sv_client.c. */
static idt3_sv_peer_t SV_Peer( netadr_t adr ) {
	idt3_sv_peer_t peer;
	Com_Memset( &peer, 0, sizeof( peer ) );
	peer.kind = adr.type;
	if ( adr.type == NA_IP ) Com_Memcpy( peer.address, adr.ip, sizeof( adr.ip ) );
	else if ( adr.type == NA_IP6 ) Com_Memcpy( peer.address, adr.ip6, sizeof( adr.ip6 ) );
	peer.port = adr.port;
	peer.scope = adr.scope_id;
	return peer;
}

static void SVC_Status( netadr_t f ) { printf( "getstatus\n" ); }
static void SVC_Info( netadr_t f ) { printf( "getinfo\n" ); }
static void SV_GetChallenge( netadr_t f ) { printf( "getchallenge\n" ); }
static void SV_DirectConnect( netadr_t f ) { printf( "connect\n" ); }
static void SV_AuthorizeIpPacket( netadr_t f ) { printf( "ipAuthorize\n" ); }
static void SVC_RemoteCommand( netadr_t f, msg_t *m ) { printf( "rcon\n" ); }
static qboolean SV_Netchan_Process( client_t *cl, msg_t *m ) {
	printf( "netchan seat %d\n", (int)( cl - svs.clients ) );
	return netchanOk;
}
static void SV_ExecuteClientMessage( client_t *cl, msg_t *m ) { printf( "execute seat %d\n", (int)( cl - svs.clients ) ); }

#include REGION

static unsigned long long state = 0x2545f4914f6cdd1dULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
#define PICK( a ) ( a[next32() % ( sizeof( a ) / sizeof( a[0] ) )] )

/* A small pool of addresses so seats and senders collide often. */
static netadr_t address( void ) {
	static const netadrtype_t kinds[] = { NA_BAD, NA_BOT, NA_LOOPBACK, NA_BROADCAST, NA_IP, NA_IP, NA_IP, NA_IP6, NA_IP6, NA_MULTICAST6 };
	static const unsigned short ports[] = { 27960, 27961, 0, 65535 };
	netadr_t a;
	memset( &a, 0, sizeof( a ) );
	a.type = PICK( kinds );
	a.port = PICK( ports );
	a.scope_id = next32() % 2;
	if ( a.type == NA_IP ) { a.ip[0] = 10; a.ip[3] = next32() % 3; }
	if ( a.type == NA_IP6 ) { a.ip6[0] = 0xfe; a.ip6[15] = next32() % 3; a.ip6[7] = next32() % 4 == 0; }
	/* bytes of the other family left over: must not matter */
	if ( next32() % 4 == 0 ) a.ip[1] = next32();
	if ( next32() % 4 == 0 ) a.ip6[3] = next32();
	return a;
}

int main( int argc, char **argv ) {
	static const char *words[] = { "getstatus", "GETSTATUS", "getinfo", "GetInfo", "getchallenge", "connect",
		"CONNECT", "Connect", "connectx", "conn", "ipAuthorize", "ipauthorize", "rcon", "RCON", "disconnect",
		"Disconnect", "getservers", "", "status", "\xe9rcon" };
	static const int qports[] = { 0, 1, 7, 27, 65535, 65536 + 7, -1, -65536 + 27 };
	static byte buffer[MAX_MSGLEN];
	int cases, c, i;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	cases = argc > 2 ? atoi( argv[2] ) : 100;
	for ( c = 0; c < cases; c++ ) {
		msg_t msg;
		netadr_t from = address();
		int kind = next32() % 8;

		maxclients_.integer = 1 + next32() % ( next32() % 4 ? 8 : MAX_CLIENTS );
		memset( &svs, 0, sizeof( svs ) );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			client_t *cl = &svs.clients[i];
			cl->state = next32() % 3 ? next32() % 5 : CS_FREE;
			cl->netchan.remoteAddress = next32() % 3 ? from : address();
			if ( next32() % 4 == 0 ) cl->netchan.remoteAddress.port ^= 1;
			cl->netchan.qport = PICK( qports );
		}
		netchanOk = next32() % 4 != 0;
		svs.time = c;

		/* the packet: only cursize bytes written, the rest of the buffer is left from before */
		memset( &msg, 0, sizeof( msg ) );
		msg.data = buffer;
		msg.maxsize = sizeof( buffer );
		if ( kind < 3 ) {	/* connectionless */
			char text[64];
			const char *w = PICK( words );
			snprintf( text, sizeof( text ), "%s%s", w, next32() % 2 ? " \"\\qport\\7\"" : "" );
			memset( buffer, 0xff, 4 );
			msg.cursize = 4 + strlen( text ) + ( next32() % 2 );
			if ( next32() % 6 == 0 ) msg.cursize = 4 + next32() % 8;	/* cut short */
			memcpy( buffer + 4, text, msg.cursize - 4 < (int)strlen( text ) + 1 ? msg.cursize - 4 : strlen( text ) + 1 );
		} else {	/* game traffic */
			int q = next32() % 3 ? PICK( qports ) : (int)next32();
			msg.cursize = next32() % 6 ? 6 + next32() % 10 : next32() % 7;
			for ( i = 0; i < msg.cursize; i++ ) buffer[i] = next32();
			if ( msg.cursize >= 6 ) { buffer[4] = q; buffer[5] = q >> 8; }
			if ( msg.cursize >= 4 && next32() % 5 == 0 ) { buffer[0] = buffer[1] = buffer[2] = 0xff; buffer[3] = next32() % 2 ? 0xff : 0xfe; }
		}

		printf( "case %d: %s, %d bytes, %d seats\n", c, NET_AdrToString( from ), msg.cursize, maxclients_.integer );
		SV_PacketEvent( from, &msg );
		for ( i = 0; i < maxclients_.integer; i++ ) {
			client_t *cl = &svs.clients[i];
			if ( cl->lastPacketTime ) printf( "seat %d heard at %d\n", i, cl->lastPacketTime );
			printf( "%d:%d ", i, cl->netchan.remoteAddress.port );
		}
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
