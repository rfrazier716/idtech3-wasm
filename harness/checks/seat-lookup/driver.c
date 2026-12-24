/*
 * Seat lookup: SV_GetPlayerByHandle and SV_GetPlayerByNum (sv_ccmds.c), built with
 * -DIDT3_C_SEATS (the reference bodies). check.py extracts the C regions and names them
 * in REGION and QSHARED. It generates the seatings and arguments from a fixed seed,
 * prints the reference console and chosen seats, and writes each sequence to the
 * stream the Rust arm (drive.rs, over rust/server's player lookup) reads. Every
 * printed byte has to be equal.
 *
 * usage: driver STREAM SEQUENCES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_CLIENTS 64
#define MAX_NAME_LENGTH 32
#define Q_COLOR_ESCAPE '^'
#define Com_Memcpy memcpy
typedef struct { int state; char name[MAX_NAME_LENGTH]; } client_t;
static struct { client_t *clients; } svs;
static struct { int integer; } running, maxclients, *com_sv_running = &running, *sv_maxclients = &maxclients;
static char log_[1 << 16];
static char argv_[4][128];
static int argc_;
static client_t clients[MAX_CLIENTS];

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
static int Q_stricmp( const char *s1, const char *s2 );
#include QSHARED
static int Q_stricmp( const char *s1, const char *s2 ) { return Q_stricmpn( s1, s2, 99999 ); }
/* No sv_seats.h: it declared the deleted idt3_rs_sv_player_* seams,
 * which only the non-reference arm called. With IDT3_C_SEATS defined
 * (check.py) the extracted region is the C reference body and names
 * neither seam, so the include was dead weight that rotted when
 * M3.13 deleted the header with the seams. */
/* The product's atoi wraps at 32 bits (the wasm libc); native glibc atoi
 * clamps through strtol, so a 20-digit handle would read -1 here and the
 * wrapped value in the product. The reference arm reads through the
 * wrapping form the product has. */
static int wrapping_atoi( const char *s ) {
	int n = 0, sign = 1;
	while ( *s == ' ' || *s == '\t' || *s == '\n' ) s++;
	if ( *s == '-' ) { sign = -1; s++; }
	else if ( *s == '+' ) s++;
	for ( ; *s >= '0' && *s <= '9'; s++ ) n = n * 10 + (*s - '0');
	return sign * n;
}
#define atoi wrapping_atoi
#include REGION
#undef atoi

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static void write_hex( FILE *stream, const char *text ) {
	const unsigned char *s = (const unsigned char *)text;
	if ( !*s ) {
		fputs( "-", stream );
		return;
	}
	for ( ; *s; s++ ) fprintf( stream, "%02x", *s );
}

int main( int argc, char **argv ) {
	static const char *names[] = { "Angelyss", "^1Ang^7elyss", "Beret", "^^7x", "^", "a^", "Bob\x01" "by", "bob", "BOB",
		"^7^7^7Q", "3", "12", "caf\xe9", "", "Ang\x7f" "el", "^x^yz", "UPPER", "upper", "^0^1^2^3^4^5^6^7" };
	static const char *handles[] = { "0", "1", "2", "3", "5", "9", "12", "63", "64", "65", "-1", "+1", "007", "x", "",
		"angelyss", "ANGELYSS", "Beret", "beret", "bob", "Bobby", "Bob\x01" "by", "Q", "upper", "UPPER", "caf\xe9",
		"4294967296", "4294967297", "2147483648", "99999999999999999999", "^7x", "x", "a^", "^", "Angel yss" };
	int sequences, s, step;
	FILE *stream = fopen( argv[1], "w" );

	sequences = argc > 2 ? atoi( argv[2] ) : 100;
	svs.clients = clients;
	for ( s = 0; s < sequences; s++ ) {
		int i;
		memset( clients, 0, sizeof( clients ) );
		maxclients.integer = chance( 25 ) ? 64 : 1 + (int)( next32() % 10 );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			if ( chance( 60 ) ) {
				clients[i].state = 1 + (int)( next32() % 4 );
				strncpy( clients[i].name, pick( names, (int)( sizeof( names ) / sizeof( names[0] ) ) ), MAX_NAME_LENGTH - 1 );
			}
		}
		fprintf( stream, "sequence %d\n", maxclients.integer );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			fprintf( stream, "seat %d ", clients[i].state );
			write_hex( stream, clients[i].name );
			fputc( '\n', stream );
		}
		for ( step = 0; step < 30; step++ ) {
			client_t *cl;
			running.integer = !chance( 10 );
			log_[0] = 0;
			argc_ = chance( 8 ) ? 1 : 2;
			strcpy( argv_[0], "kick" );
			if ( chance( 85 ) ) strcpy( argv_[1], pick( handles, (int)( sizeof( handles ) / sizeof( handles[0] ) ) ) );
			else snprintf( argv_[1], sizeof( argv_[1] ), "%u", next32() % ( maxclients.integer + 2 ) );
			fprintf( stream, "step %d %d ", running.integer, argc_ );
			write_hex( stream, argv_[1] );
			fputc( '\n', stream );
			cl = SV_GetPlayerByHandle();
			printf( "%d.%d handle %s: %d\n%s", s, step, argc_ > 1 ? argv_[1] : "-", cl ? (int)( cl - clients ) : -1, log_ );
			log_[0] = 0;
			cl = SV_GetPlayerByNum();
			printf( "%d.%d number %s: %d\n%s", s, step, argc_ > 1 ? argv_[1] : "-", cl ? (int)( cl - clients ) : -1, log_ );
		}
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
