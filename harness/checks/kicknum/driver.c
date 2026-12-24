/*
 * Kick by number: what the operator's kicknum and clientkick do to the numbered seat
 * (SV_KickNum_f). Built around the reference bodies (IDT3_C_KICKS in sv_ccmds.c, extracted by
 * check.py; IMPL names the file). Generates the rooms and arguments, runs them through the
 * reference, prints the console, the clients dropped and the zombie stamps, and writes the
 * stream the Rust arm (drive.rs, server::Server::operator_orders) reads. Both arms print the
 * same text. The number lookup copy below reads with the host libc atoi; for the generated
 * overflow argument (99999999999) its 32-bit wrap is the domain's wrapping value, so no
 * stand-in is needed.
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
static const char *argv0 = "kicknum";

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	size_t n = strlen( log_ );
	va_start( ap, fmt );
	vsnprintf( log_ + n, sizeof( log_ ) - n, fmt, ap );
	va_end( ap );
}
static void Com_Memcpy( void *d, const void *s, size_t n ) { memcpy( d, s, n ); }
static int Cmd_Argc( void ) { return argc_; }
static char *Cmd_Argv( int i ) { return i == 1 ? argv1 : i == 0 ? (char *)argv0 : (char *)""; }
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


/* SV_GetPlayerByNum, the C reference (sv_ccmds.c, IDT3_C_SEATS branch), verbatim; the
   product's number lookup is the seat-lookup check's */
static client_t *SV_GetPlayerByNum( void ) {
	client_t	*cl;
	int			i;
	int			idnum;
	char		*s;

	// make sure server is running
	if ( !com_sv_running->integer ) {
		return NULL;
	}

	if ( Cmd_Argc() < 2 ) {
		Com_Printf( "No player specified.\n" );
		return NULL;
	}

	s = Cmd_Argv(1);

	for (i = 0; s[i]; i++) {
		if (s[i] < '0' || s[i] > '9') {
			Com_Printf( "Bad slot number: %s\n", s);
			return NULL;
		}
	}
	idnum = atoi( s );
	if ( idnum < 0 || idnum >= sv_maxclients->integer ) {
		Com_Printf( "Bad client slot: %i\n", idnum );
		return NULL;
	}

	cl = &svs.clients[idnum];
	if ( !cl->state ) {
		Com_Printf( "Client %i is not active\n", idnum );
		return NULL;
	}
	return cl;
}

static char *va( const char *fmt, ... ) {
	static char buf[2][64];
	static int which;
	va_list ap;
	which ^= 1;
	va_start( ap, fmt );
	vsnprintf( buf[which], sizeof( buf[which] ), fmt, ap );
	va_end( ap );
	return buf[which];
}

#include IMPL

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }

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
	static const char *odd[] = { "", "-1", "x", "1x", " 1", "007", "99999999999", "+2", "0" };
	int cases, c, i;
	FILE *stream;

	stream = fopen( argv[1], "w" );
	if ( !stream ) return 1;
	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( c = 0; c < cases; c++ ) {
		running.integer = !chance( 5 );
		maxclients.integer = 1 + (int)( next32() % MAX_CLIENTS );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			memset( &clients[i], 0, sizeof( clients[i] ) );
			clients[i].state = chance( 75 ) ? 3 : 0;
			clients[i].netchan.remoteAddress.type = chance( 15 ) ? NA_LOOPBACK : chance( 40 ) ? NA_BOT : NA_IP;
			sprintf( clients[i].name, "p%d", i );
		}
		argc_ = chance( 90 ) ? 2 : (int)( next32() % 4 );
		argv0 = chance( 50 ) ? "kicknum" : "clientkick";
		if ( chance( 85 ) ) {
			sprintf( argv1, "%u", next32() % 20 );
		} else {
			strcpy( argv1, odd[next32() % 9] );
		}
		fprintf( stream, "case %d %d %d %s %d", running.integer, maxclients.integer, argc_, argv0, svs.time );
		write_hex( stream, argv1 );
		fprintf( stream, "\n" );
		for ( i = 0; i < MAX_CLIENTS; i++ )
			fprintf( stream, "seat %d %d\n", clients[i].state, (int)clients[i].netchan.remoteAddress.type );
		log_[0] = 0;
		SV_KickNum_f();
		for ( i = 0; i < MAX_CLIENTS; i++ ) if ( clients[i].lastPacketTime ) Com_Printf( "zombie %d %d\n", i, clients[i].lastPacketTime );
		svs.time += 50;
		printf( "%d:\n%s", c, log_ );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
