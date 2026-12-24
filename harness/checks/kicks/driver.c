/*
 * Kicks: which seats the operator's kick, kickall and kickbots drop (SV_Kick_f, SV_KickAll_f,
 * SV_KickBots_f). Built around the reference bodies (IDT3_C_KICKS in sv_ccmds.c, extracted by
 * check.py; IMPL names the file). Generates the rooms and commands, runs them through the
 * reference, prints the console and the clients dropped in order, and writes the stream the
 * Rust arm (drive.rs, server::Server::operator_orders) reads. Both arms print the same text.
 *
 * usage: driver STREAM CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_CLIENTS 16
#define MAX_NAME_LENGTH 32
#define Q_COLOR_ESCAPE '^'
typedef enum { NA_BOT, NA_BAD, NA_LOOPBACK, NA_BROADCAST, NA_IP, NA_IP6 } netadrtype_t;
typedef struct { netadrtype_t type; } netadr_t;
typedef struct { netadr_t remoteAddress; } netchan_t;
typedef struct { int state; int lastPacketTime; netchan_t netchan; char name[MAX_NAME_LENGTH]; } client_t;

static client_t clients[MAX_CLIENTS];
static struct { client_t *clients; int time; } svs = { clients, 777 };
static struct { int integer; } running, maxclients,
	*com_sv_running = &running, *sv_maxclients = &maxclients;

static char log_[262144];
static int argc_;
static char argv1[64];

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	size_t n = strlen( log_ );
	va_start( ap, fmt );
	vsnprintf( log_ + n, sizeof( log_ ) - n, fmt, ap );
	va_end( ap );
}
static void Com_Memcpy( void *d, const void *s, size_t n ) { memcpy( d, s, n ); }
static int Cmd_Argc( void ) { return argc_; }
static char *Cmd_Argv( int i ) { return i == 1 ? argv1 : (char *)""; }
static void SV_DropClient( client_t *cl, const char *reason ) {
	Com_Printf( "drop %d: %s\n", (int)( cl - clients ), reason );
}
static int Q_stricmp( const char *a, const char *b ) {
	for ( ; *a && toupper( (unsigned char)*a ) == toupper( (unsigned char)*b ); a++, b++ );
	return toupper( (unsigned char)*a ) - toupper( (unsigned char)*b );
}
static void Q_strncpyz( char *d, const char *s, int size ) { strncpy( d, s, size ); d[size - 1] = 0; }
/* q_shared.c, verbatim */
static qboolean Q_IsColorString( const char *p ) {
	if ( !p ) return qfalse;
	if ( p[0] != Q_COLOR_ESCAPE ) return qfalse;
	if ( p[1] == 0 ) return qfalse;
	if ( p[1] < 0 ) return qfalse;
	return isalnum( p[1] ) ? qtrue : qfalse;
}
static char *Q_CleanStr( char *string ) {
	char *d = string, *s = string;
	int c;
	while ( ( c = *s ) != 0 ) {
		if ( Q_IsColorString( s ) ) {
			s++;
		} else if ( c >= 0x20 && c <= 0x7E ) {
			*d++ = c;
		}
		s++;
	}
	*d = '\0';
	return string;
}

/* SV_GetPlayerByHandle, the C reference (sv_ccmds.c, IDT3_C_SEATS branch), verbatim */
static client_t *SV_GetPlayerByHandle( void ) {
	client_t	*cl;
	int			i;
	char		*s;
	char		cleanName[64];

	if ( !com_sv_running->integer ) {
		return NULL;
	}
	if ( Cmd_Argc() < 2 ) {
		Com_Printf( "No player specified.\n" );
		return NULL;
	}
	s = Cmd_Argv(1);
	for(i = 0; s[i] >= '0' && s[i] <= '9'; i++);
	if(!s[i])
	{
		int plid = atoi(s);
		if(plid >= 0 && plid < sv_maxclients->integer)
		{
			cl = &svs.clients[plid];
			if(cl->state)
				return cl;
		}
	}
	for ( i=0, cl=svs.clients ; i < sv_maxclients->integer ; i++,cl++ ) {
		if ( !cl->state ) {
			continue;
		}
		if ( !Q_stricmp( cl->name, s ) ) {
			return cl;
		}
		Q_strncpyz( cleanName, cl->name, sizeof(cleanName) );
		Q_CleanStr( cleanName );
		if ( !Q_stricmp( cleanName, s ) ) {
			return cl;
		}
	}
	Com_Printf( "Player %s is not on the server\n", s );
	return NULL;
}

#include IMPL

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static void make_name( char *name, size_t size ) {
	static const char *bits[] = { "a", "Grunt", "^1", "^7", "^", "^-", "\xe9", " ", "Sarge",
		"^a", "all", "ALL", "allbots", "AllBots", "0", "12", "x^", "\x01", "bot" };
	int n = 1 + (int)( next32() % 3 ), i;
	name[0] = 0;
	for ( i = 0; i < n; i++ ) strncat( name, pick( bits, 19 ), size - strlen( name ) - 1 );
}

static void ask_for( char *dest, const char *name ) {
	char plain[MAX_NAME_LENGTH];
	int i;
	Q_strncpyz( plain, name, sizeof( plain ) );
	if ( chance( 50 ) ) Q_CleanStr( plain );
	for ( i = 0; plain[i]; i++ ) if ( chance( 40 ) ) plain[i] = (char)( isupper( (unsigned char)plain[i] ) ? tolower( (unsigned char)plain[i] ) : toupper( (unsigned char)plain[i] ) );
	strcpy( dest, plain );
}

static void write_hex( FILE *stream, const char *text ) {
	const unsigned char *p = (const unsigned char *)text;
	if ( !*p ) {
		fprintf( stream, " -" );
		return;
	}
	fprintf( stream, " " );
	for ( ; *p; p++ ) fprintf( stream, "%02x", *p );
}

int main( int argc, char **argv ) {
	int cases, c, i, command;
	FILE *stream;

	stream = fopen( argv[1], "w" );
	if ( !stream ) return 1;
	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( c = 0; c < cases; c++ ) {
		running.integer = !chance( 5 );
		maxclients.integer = 1 + (int)( next32() % MAX_CLIENTS );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			memset( &clients[i], 0, sizeof( clients[i] ) );
			clients[i].state = chance( 70 ) ? 3 : 0;
			clients[i].netchan.remoteAddress.type = chance( 10 ) ? NA_LOOPBACK : chance( 40 ) ? NA_BOT : NA_IP;
			make_name( clients[i].name, sizeof( clients[i].name ) );
		}
		argc_ = chance( 85 ) ? 2 : (int)( next32() % 4 );
		if ( chance( 40 ) ) {
			ask_for( argv1, clients[next32() % MAX_CLIENTS].name );
		} else if ( chance( 40 ) ) {
			static const char *words[] = { "all", "ALL", "allbots", "AllBots", "", "everyone", "alls" };
			strcpy( argv1, pick( words, 7 ) );
		} else if ( chance( 50 ) ) {
			sprintf( argv1, "%u", next32() % 20 );
		} else {
			make_name( argv1, sizeof( argv1 ) );
		}
		command = (int)( next32() % 3 );
		fprintf( stream, "case %d %d %d %d", running.integer, maxclients.integer, argc_, command );
		write_hex( stream, argv1 );
		fprintf( stream, "\n" );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			fprintf( stream, "seat %d %d", clients[i].state, (int)clients[i].netchan.remoteAddress.type );
			write_hex( stream, clients[i].name );
			fprintf( stream, "\n" );
		}
		for ( i = 0; i < MAX_CLIENTS; i++ ) clients[i].lastPacketTime = 0;
		log_[0] = 0;
		switch ( command ) {
		case 0: SV_Kick_f(); break;
		case 1: SV_KickAll_f(); break;
		default: SV_KickBots_f(); break;
		}
		for ( i = 0; i < MAX_CLIENTS; i++ ) if ( clients[i].lastPacketTime ) Com_Printf( "zombie %d %d\n", i, clients[i].lastPacketTime );
		printf( "%d:\n%s", c, log_ );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
