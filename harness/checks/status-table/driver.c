/*
 * Status table: what the server console prints for the operator's status command
 * (SV_Status_f). Built around the reference body (the IDT3_C_STATUS body of
 * sv_ccmds.c, extracted by check.py; IMPL names it). It generates the server
 * states from a fixed seed, prints the reference console, and writes each case
 * to the stream the Rust arm (drive.rs, over rust/server's operator
 * composition) reads. Every printed byte has to be equal.
 *
 * usage: driver STREAM CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_STRING_CHARS 1024
#define MAX_CLIENTS 16
#define PERS_SCORE 0
#define Q_COLOR_ESCAPE '^'
typedef enum { CS_FREE, CS_ZOMBIE, CS_CONNECTED, CS_PRIMED, CS_ACTIVE } clientState_t;
typedef struct { char text[64]; } netadr_t;
typedef struct { netadr_t remoteAddress; } netchan_t;
typedef struct { int persistant[16]; } playerState_t;
typedef struct {
	clientState_t state;
	char name[32];
	int ping, rate;
	netchan_t netchan;
} client_t;

static client_t clients[MAX_CLIENTS];
static playerState_t players[MAX_CLIENTS];
static struct { client_t *clients; } svs = { clients };
static struct { int integer; char *string; } running, maxclients, mapname,
	*com_sv_running = &running, *sv_maxclients = &maxclients, *sv_mapname = &mapname;

static char log_[65536];

static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	size_t n = strlen( log_ );
	va_start( ap, fmt );
	vsnprintf( log_ + n, sizeof( log_ ) - n, fmt, ap );
	va_end( ap );
}
static playerState_t *SV_GameClientNum( int i ) { return &players[i]; }
static const char *NET_AdrToString( netadr_t a ) {
	static char s[64];
	strcpy( s, a.text );
	return s;
}
/* q_shared.c, verbatim */
static qboolean Q_IsColorString( const char *p ) {
	if ( !p ) return qfalse;
	if ( p[0] != Q_COLOR_ESCAPE ) return qfalse;
	if ( p[1] == 0 ) return qfalse;
	if ( p[1] < 0 ) return qfalse;
	return isalnum( p[1] ) ? qtrue : qfalse;
}

#include IMPL

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static int number( void ) {
	static const int edges[] = { 0, 1, -1, 9, 10, 99, 100, 9998, 9999, 10000, 99999, 100000, -99999,
		-100000, 2147483647, -2147483647 - 1, 25000, 999 };
	return chance( 40 ) ? edges[next32() % 18] : (int)( next32() % 2000 ) - 300;
}

static void make_name( char *name, size_t size ) {
	static const char *bits[] = { "a", "Grunt", "^1", "^7", "^", "^^", "^-", "^\xe9", "\xe9", " ", "Sarge",
		"^a", "^Z", "^0", "0123456789", "x^" };
	int n = (int)( next32() % 8 ), i;
	name[0] = 0;
	for ( i = 0; i < n; i++ ) {
		strncat( name, pick( bits, 16 ), size - strlen( name ) - 1 );
	}
}

static void write_hex( FILE *stream, const char *text ) {
	const unsigned char *s = (const unsigned char *)text;
	if ( !*s ) {
		fputs( "-", stream );
		return;
	}
	for ( ; *s; s++ ) fprintf( stream, "%02x", *s );
}

int main( int argc, char **argv ) {
	static const char *addresses[] = { "bot", "loopback", "10.0.0.1:27960", "192.168.100.200:65535",
		"[::1]:27960", "[fe80:1234:5678:9abc:def0:1234:5678:9abc]:27960",
		"[1234:5678:9abc:def0:1234:5678:9abc:def0]:2796", "1.2.3.4:5", "" };
	static const char *maps[] = { "oa_dm1", "aggressor", "", "a_very_long_map_name_for_the_table" };
	int cases, c, i;
	FILE *stream = fopen( argv[1], "w" );

	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( c = 0; c < cases; c++ ) {
		running.integer = !chance( 5 );
		maxclients.integer = 1 + (int)( next32() % MAX_CLIENTS );
		mapname.string = (char *)pick( maps, 4 );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			client_t *cl = &clients[i];
			memset( cl, 0, sizeof( *cl ) );
			cl->state = (clientState_t)( next32() % 5 );
			make_name( cl->name, sizeof( cl->name ) );
			cl->ping = number();
			cl->rate = number();
			strcpy( cl->netchan.remoteAddress.text, pick( addresses, 9 ) );
			players[i].persistant[PERS_SCORE] = number();
		}
		fprintf( stream, "case %d %d ", running.integer, maxclients.integer );
		write_hex( stream, mapname.string );
		fputc( '\n', stream );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			client_t *cl = &clients[i];
			fprintf( stream, "seat %d %d %d %d ", (int)cl->state, cl->ping, cl->rate,
				players[i].persistant[PERS_SCORE] );
			write_hex( stream, cl->name );
			fputc( ' ', stream );
			write_hex( stream, cl->netchan.remoteAddress.text );
			fputc( '\n', stream );
		}
		log_[0] = 0;
		SV_Status_f();
		printf( "%d:\n%s", c, log_ );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
