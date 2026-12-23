/*
 * The connectionless path of the stock server: SV_PacketEvent and what it
 * reaches for a datagram that is not game traffic (SV_ConnectionlessPacket,
 * SVC_Status, SVC_Info, SVC_RemoteCommand, SV_GetChallenge,
 * SV_AuthorizeIpPacket, and SV_DirectConnect up to "newcl = &temp"), the
 * reference arms of sv_main.c and sv_client.c (IDT3_C_FLOOD, IDT3_C_BROWSER,
 * IDT3_C_RCON, IDT3_C_ROUTE, IDT3_C_CHALLENGES, IDT3_C_BANS). check.py
 * extracts them into REGION. drive.rs prints the same from server::Lobby;
 * the lines have to be equal.
 *
 * usage: driver STREAM      reads a stream (README.md) and prints the effects
 *        driver squeeze     reads hex texts, one per line, and prints each as
 *                           NET_OutOfBandData sends it (Huff_Compress past 12)
 *
 * Built with -DSTANDALONE for "build standalone" streams.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

#include "server/server.h"

serverStatic_t	svs;
serverBan_t		serverBans[SERVER_MAXBANS];
int				serverBansCount;

static cvar_t	maxclients, privateClients, hostname, mapname, gametype, pure, minPing, maxPing,
				rconPassword, reconnectlimit, strictAuth, voipProtocol, gamename, protocol,
				legacyprotocol, standalone;
cvar_t	*sv_maxclients = &maxclients, *sv_privateClients = &privateClients, *sv_hostname = &hostname,
		*sv_mapname = &mapname, *sv_gametype = &gametype, *sv_pure = &pure, *sv_minPing = &minPing,
		*sv_maxPing = &maxPing, *sv_rconPassword = &rconPassword, *sv_reconnectlimit = &reconnectlimit,
#ifndef STANDALONE
		*sv_strictAuth = &strictAuth,
#endif
#ifdef USE_VOIP
		*sv_voipProtocol = &voipProtocol,
#endif
		*com_gamename = &gamename, *com_protocol = &protocol, *com_standalone = &standalone;
#ifdef LEGACY_PROTOCOL
cvar_t	*com_legacyprotocol = &legacyprotocol;
#endif
cvar_t	*cl_shownet;	// msg.c

#define MAX_TEXT	4096
static char		strings[16][MAX_TEXT];	// the cvars' strings, the serverinfo, fs_game
#define S_RCON		strings[0]
#define S_INFO		strings[1]
#define S_GAMENAME	strings[2]
#define S_HOSTNAME	strings[3]
#define S_MAPNAME	strings[4]
#define S_VOICE		strings[5]
#define S_GAME		strings[6]
#define S_STRICT	strings[7]

static client_t			clients[MAX_CLIENTS];
static playerState_t	players[MAX_CLIENTS];
static int				single, needpass;
static netadr_t			resolve;	// what AUTHORIZE_SERVER_NAME resolves to; NA_BAD for nothing

/* ------------------------------------------------------------ the datagram */

static int		now;		// Sys_Milliseconds()
static netadr_t	sender;
static char		senderText[MAX_TEXT];
static int		senderLan;

/* ------------------------------------------------------------ what was done */

static char	console[64 * MAX_TEXT], effects[64 * MAX_TEXT];
static int	draws, drawTotal, queued[256], numQueued, nextQueued;

static void Escape( char *out, const char *text, int length ) {
	int i;
	out += strlen( out );
	for ( i = 0; i < length; i++ ) {
		unsigned char c = text[i];
		if ( c == '\\' ) { *out++ = '\\'; *out++ = '\\'; }
		else if ( c == '\n' ) { *out++ = '\\'; *out++ = 'n'; }
		else if ( c >= 0x20 && c <= 0x7e ) *out++ = c;
		else out += sprintf( out, "\\x%02x", c );
	}
	*out = 0;
}

static void PeerText( char *out, netadr_t a ) {
	int i;
	out += sprintf( out, "%d:", a.type );
	if ( a.type == NA_IP ) for ( i = 0; i < 4; i++ ) out += sprintf( out, "%02x", a.ip[i] );
	else if ( a.type == NA_IP6 ) for ( i = 0; i < 16; i++ ) out += sprintf( out, "%02x", a.ip6[i] );
	else out += sprintf( out, "-" );
	sprintf( out, ":%d:%lu", a.port, (unsigned long)a.scope_id );
}

static void Effect( const char *head, const char *text, int length ) {
	strcat( effects, head );
	Escape( effects, text, length );
	strcat( effects, "\n" );
}

/* The scripted rand(): the queued values, then a fixed sequence by the
   number of draws so far (drive.rs's Draws). */
static int DriverRand( void ) {
	int value = nextQueued < numQueued ? queued[nextQueued++] : ( ( drawTotal * 7919 + 13 ) & 0x7fff );
	drawTotal++;
	draws++;
	return value;
}

/* ------------------------------------------------------------ engine stubs */

static char		*rd_buffer;
static int		rd_buffersize;
static void		( *rd_flush )( char *buffer );

static void Line( int developer, const char *msg ) {
	if ( rd_buffer ) {	// common.c: Com_Printf into the redirect
		if ( ( strlen( msg ) + strlen( rd_buffer ) ) > ( rd_buffersize - 1 ) ) {
			rd_flush( rd_buffer );
			*rd_buffer = 0;
		}
		Q_strcat( rd_buffer, rd_buffersize, msg );
		return;
	}
	strcat( console, developer ? "console dev " : "console note " );
	Escape( console, msg, strlen( msg ) );
	strcat( console, "\n" );
}

void QDECL Com_Printf( const char *fmt, ... ) {
	va_list ap;
	char msg[MAXPRINTMSG];
	va_start( ap, fmt );
	Q_vsnprintf( msg, sizeof( msg ), fmt, ap );
	va_end( ap );
	Line( 0, msg );
}

void QDECL Com_DPrintf( const char *fmt, ... ) {
	va_list ap;
	char msg[MAXPRINTMSG];
	va_start( ap, fmt );
	Q_vsnprintf( msg, sizeof( msg ), fmt, ap );
	va_end( ap );
	Line( 1, msg );
}

void QDECL Com_Error( int code, const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	printf( "Com_Error: " );
	vprintf( fmt, ap );
	va_end( ap );
	exit( 2 );
}

void Com_BeginRedirect( char *buffer, int buffersize, void ( *flush )( char * ) ) {
	if ( !buffer || !buffersize || !flush ) return;
	rd_buffer = buffer;
	rd_buffersize = buffersize;
	rd_flush = flush;
	*rd_buffer = 0;
}

void Com_EndRedirect( void ) {
	if ( rd_flush ) rd_flush( rd_buffer );
	rd_buffer = NULL;
	rd_buffersize = 0;
	rd_flush = NULL;
}

int Sys_Milliseconds( void ) { return now; }

float Cvar_VariableValue( const char *name ) {
	if ( !strcmp( name, "g_gametype" ) ) return single ? GT_SINGLE_PLAYER : 0;
	return 0;	// ui_singlePlayerActive
}
int Cvar_VariableIntegerValue( const char *name ) { return !strcmp( name, "g_needpass" ) ? needpass : 0; }
char *Cvar_VariableString( const char *name ) { return !strcmp( name, "fs_game" ) ? S_GAME : ""; }
char *Cvar_InfoString( int bit ) { return S_INFO; }

/* Every address C prints here is the sender's; its text comes with it. */
const char *NET_AdrToString( netadr_t a ) {
	if ( a.type != sender.type || memcmp( a.ip, sender.ip, 4 ) || memcmp( a.ip6, sender.ip6, 16 )
			|| a.port != sender.port ) {
		printf( "NET_AdrToString of another address\n" );
		exit( 2 );
	}
	return senderText;
}
qboolean NET_IsLocalAddress( netadr_t adr ) { return adr.type == NA_LOOPBACK; }
qboolean Sys_IsLANAddress( netadr_t adr ) { return senderLan; }
int NET_StringToAdr( const char *s, netadr_t *a, netadrtype_t family ) {
	*a = resolve;
	return a->type != NA_BAD;
}

void QDECL NET_OutOfBandPrint( netsrc_t sock, netadr_t adr, const char *format, ... ) {
	va_list ap;
	char text[MAX_MSGLEN], head[128];
	va_start( ap, format );
	Q_vsnprintf( text, sizeof( text ), format, ap );
	va_end( ap );
	strcpy( head, "send " );
	PeerText( head + strlen( head ), adr );
	strcat( head, " " );
	Effect( head, text, strlen( text ) );
}

void __real_Cmd_ExecuteString( const char *text );
void __wrap_Cmd_ExecuteString( const char *text ) {
	Effect( "exec ", text, strlen( text ) );
	Com_Printf( "ran %s\n", text );
}

qboolean SV_Netchan_Process( client_t *cl, msg_t *msg ) {
	sprintf( effects + strlen( effects ), "game %d\n", (int)( cl - svs.clients ) );
	return qfalse;
}
void SV_ExecuteClientMessage( client_t *cl, msg_t *msg ) {}
playerState_t *SV_GameClientNum( int num ) { return &players[num]; }

/* SV_DirectConnect reaches "newcl = &temp": what it continues with. */
static void DriverConnected( const char *userinfo, int qport, int challenge, int compat ) {
	char head[128];
	sprintf( head, "connect qport=%d challenge=%d compat=%d userinfo=", qport, challenge, compat );
	Effect( head, userinfo, strlen( userinfo ) );
}

#define rand DriverRand
#include REGION
#undef rand

/* ------------------------------------------------------------ the stream */

static int Unhex( const char *hex, char *out, int size ) {
	int n = 0;
	if ( !strcmp( hex, "-" ) ) hex = "";
	while ( hex[0] && hex[1] && n < size - 1 ) {
		unsigned v;
		sscanf( hex, "%2x", &v );
		out[n++] = v;
		hex += 2;
	}
	out[n] = 0;
	return n;
}

/* KIND:ADDR:PORT:SCOPE, or none (NA_BAD). */
static netadr_t Peer( const char *token ) {
	netadr_t a;
	char kind[16], address[64], bytes[32];
	unsigned port, scope;
	memset( &a, 0, sizeof( a ) );
	if ( !strcmp( token, "none" ) ) return a;
	if ( sscanf( token, "%15[^:]:%63[^:]:%u:%u", kind, address, &port, &scope ) != 4 ) {
		printf( "bad peer %s\n", token );
		exit( 2 );
	}
	a.type = atoi( kind );
	if ( a.type == NA_IP ) Unhex( address, bytes, 5 ), memcpy( a.ip, bytes, 4 );
	if ( a.type == NA_IP6 ) Unhex( address, bytes, 17 ), memcpy( a.ip6, bytes, 16 );
	a.port = port;
	a.scope_id = scope;
	return a;
}

static void SetCvarFloat( cvar_t *cv, float value ) { cv->value = value; cv->integer = (int)value; }
static void SetCvarInt( cvar_t *cv, int value ) { cv->value = value; cv->integer = value; }
static void SetCvarString( cvar_t *cv, char *storage, const char *hex ) {
	Unhex( hex, storage, MAX_TEXT );
	cv->string = storage;
}

static void Defaults( void ) {
	int i;
	SetCvarInt( &protocol, 71 );
	SetCvarInt( &legacyprotocol, 0 );
	single = needpass = 0;
	SetCvarString( &rconPassword, S_RCON, "" );
	Unhex( "", S_INFO, MAX_TEXT );
	SetCvarFloat( &minPing, 0 );
	SetCvarFloat( &maxPing, 0 );
	SetCvarInt( &reconnectlimit, 0 );
	SetCvarString( &gamename, S_GAMENAME, "" );
	SetCvarString( &hostname, S_HOSTNAME, "" );
	SetCvarString( &mapname, S_MAPNAME, "" );
	SetCvarString( &voipProtocol, S_VOICE, "" );
	Unhex( "", S_GAME, MAX_TEXT );
	SetCvarInt( &privateClients, 0 );
	SetCvarInt( &gametype, 0 );
	SetCvarInt( &pure, 0 );
	SetCvarInt( &standalone, 0 );
#ifndef STANDALONE
	memset( &svs.authorizeAddress, 0, sizeof( svs.authorizeAddress ) );
#endif
	memset( &resolve, 0, sizeof( resolve ) );
	SetCvarString( &strictAuth, S_STRICT, "" );
	SetCvarInt( &maxclients, 8 );
	memset( clients, 0, sizeof( clients ) );
	memset( players, 0, sizeof( players ) );
	for ( i = 0; i < MAX_CLIENTS; i++ ) clients[i].netchan.remoteAddress.type = NA_BAD;
	serverBansCount = 0;
}

/* One setting line; 0 if the word is not a setting. */
static int Setting( char *word, char *rest ) {
	char a[MAX_TEXT * 2 + 8];
	if ( sscanf( rest, "%8199s", a ) < 1 ) a[0] = 0;
	if ( !strcmp( word, "maxclients" ) ) SetCvarInt( &maxclients, atoi( a ) );
	else if ( !strcmp( word, "protocol" ) ) SetCvarInt( &protocol, atoi( a ) );
	else if ( !strcmp( word, "legacy" ) ) SetCvarInt( &legacyprotocol, atoi( a ) );
	else if ( !strcmp( word, "single" ) ) single = atoi( a );
	else if ( !strcmp( word, "rcon" ) ) SetCvarString( &rconPassword, S_RCON, a );
	else if ( !strcmp( word, "serverinfo" ) ) Unhex( a, S_INFO, MAX_TEXT );
	else if ( !strcmp( word, "minping" ) ) SetCvarFloat( &minPing, atof( a ) );
	else if ( !strcmp( word, "maxping" ) ) SetCvarFloat( &maxPing, atof( a ) );
	else if ( !strcmp( word, "recon" ) ) SetCvarInt( &reconnectlimit, atoi( a ) );
	else if ( !strcmp( word, "gamename" ) ) SetCvarString( &gamename, S_GAMENAME, a );
	else if ( !strcmp( word, "hostname" ) ) SetCvarString( &hostname, S_HOSTNAME, a );
	else if ( !strcmp( word, "mapname" ) ) SetCvarString( &mapname, S_MAPNAME, a );
	else if ( !strcmp( word, "voice" ) ) SetCvarString( &voipProtocol, S_VOICE, a );
	else if ( !strcmp( word, "game" ) ) Unhex( a, S_GAME, MAX_TEXT );
	else if ( !strcmp( word, "private" ) ) SetCvarInt( &privateClients, atoi( a ) );
	else if ( !strcmp( word, "gametype" ) ) SetCvarInt( &gametype, atoi( a ) );
	else if ( !strcmp( word, "pure" ) ) SetCvarInt( &pure, atoi( a ) );
	else if ( !strcmp( word, "needpass" ) ) needpass = atoi( a );
	else if ( !strcmp( word, "standalone" ) ) SetCvarInt( &standalone, atoi( a ) );
#ifndef STANDALONE
	else if ( !strcmp( word, "authserver" ) ) svs.authorizeAddress = Peer( a );
#else
	else if ( !strcmp( word, "authserver" ) ) ;
#endif
	else if ( !strcmp( word, "resolve" ) ) resolve = Peer( a );
	else if ( !strcmp( word, "strict" ) ) SetCvarString( &strictAuth, S_STRICT, a );
	else if ( !strcmp( word, "seat" ) ) {
		int index, state, qport, last, score, ping;
		char peer[128], name[256];
		client_t *cl;
		if ( sscanf( rest, "%d %d %127s %d %d %d %d %255s", &index, &state, peer, &qport, &last,
				&score, &ping, name ) != 8 ) {
			printf( "bad seat %s\n", rest );
			exit( 2 );
		}
		cl = &clients[index];
		cl->state = state;
		cl->netchan.remoteAddress = Peer( peer );
		cl->netchan.qport = qport;
		cl->lastConnectTime = last;
		cl->ping = ping;
		Unhex( name, cl->name, sizeof( cl->name ) );
		players[index].persistant[PERS_SCORE] = score;
	} else if ( !strcmp( word, "ban" ) ) {
		char peer[128];
		int subnet, exception;
		serverBan_t *ban = &serverBans[serverBansCount++];
		sscanf( rest, "%127s %d %d", peer, &subnet, &exception );
		ban->ip = Peer( peer );
		ban->subnet = subnet;
		ban->isexception = exception;
	} else return 0;
	return 1;
}

static void Packet( char *rest, int number ) {
	static byte data[MAX_MSGLEN];
	char *field;
	msg_t msg;
	int length = 0;

	memset( &msg, 0, sizeof( msg ) );
	memset( data, 0, sizeof( data ) );
	for ( field = strtok( rest, " \t\n" ); field; field = strtok( NULL, " \t\n" ) ) {
		char *value = strchr( field, '=' );
		if ( !value ) continue;
		*value++ = 0;
		if ( !strcmp( field, "ms" ) ) now = atoi( value );
		else if ( !strcmp( field, "time" ) ) svs.time = atoi( value );
		else if ( !strcmp( field, "from" ) ) sender = Peer( value );
		else if ( !strcmp( field, "lan" ) ) senderLan = atoi( value );
		else if ( !strcmp( field, "text" ) ) Unhex( value, senderText, sizeof( senderText ) );
		else if ( !strcmp( field, "bytes" ) ) length = Unhex( value, (char *)data, sizeof( data ) + 1 );
	}
	msg.data = data;
	msg.cursize = length;
	msg.maxsize = sizeof( data );

	console[0] = effects[0] = 0;
	draws = 0;
	printf( "packet %d\n", number );
	SV_PacketEvent( sender, &msg );
	printf( "%s%sdraws %d\n", console, effects, draws );
}

static void Forget( netadr_t peer ) {
	client_t drop;
	memset( &drop, 0, sizeof( drop ) );
	drop.netchan.remoteAddress = peer;
	DriverForget( &drop );
}

static int Squeeze( void ) {
	static char line[MAX_MSGLEN * 2 + 16];
	static byte data[MAX_MSGLEN];
	while ( fgets( line, sizeof( line ), stdin ) ) {
		msg_t msg;
		int i, length;
		line[strcspn( line, "\n" )] = 0;
		memset( &msg, 0, sizeof( msg ) );
		memset( data, 0xff, 4 );
		length = Unhex( line, (char *)data + 4, sizeof( data ) - 4 );
		msg.data = data;
		msg.cursize = length + 4;
		msg.maxsize = sizeof( data );
		Huff_Compress( &msg, 12 );
		for ( i = 0; i < msg.cursize; i++ ) printf( "%02x", data[i] );
		printf( "\n" );
	}
	return 0;
}

int main( int argc, char **argv ) {
	static char line[MAX_MSGLEN * 4];
	FILE *f;
	int number = 0, inSetting = 0;

	if ( argc > 1 && !strcmp( argv[1], "squeeze" ) ) return Squeeze();
	f = fopen( argv[1], "r" );
	if ( !f ) {
		printf( "no stream %s\n", argv[1] );
		return 2;
	}
	svs.clients = clients;
	Defaults();
	while ( fgets( line, sizeof( line ), f ) ) {
		char word[64], *rest;
		line[strcspn( line, "#" )] = 0;
		if ( sscanf( line, "%63s", word ) < 1 ) continue;
		rest = strstr( line, word ) + strlen( word );
		if ( inSetting && Setting( word, rest ) ) continue;
		inSetting = 0;
		if ( !strcmp( word, "build" ) ) continue;
		else if ( !strcmp( word, "setting" ) ) { Defaults(); inSetting = 1; }
		else if ( !strcmp( word, "rand" ) ) {
			char *p = rest;
			int n, used;
			numQueued = nextQueued = 0;
			while ( numQueued < 256 && sscanf( p, "%d%n", &n, &used ) == 1 ) {
				queued[numQueued++] = n;
				p += used;
			}
		}
		else if ( !strcmp( word, "forget" ) ) { char a[128]; sscanf( rest, "%127s", a ); Forget( Peer( a ) ); }
		else if ( !strcmp( word, "clear" ) ) Com_Memset( svs.challenges, 0, sizeof( svs.challenges ) );
		else if ( !strcmp( word, "packet" ) ) Packet( rest, number++ );
		else { printf( "unknown stream line %s\n", word ); return 2; }
	}
	printf( "done\n" );
	return 0;
}
