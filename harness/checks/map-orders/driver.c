/*
 * Map orders: what SV_Map_f (sv_ccmds.c) does for a map, devmap, spmap or spdevmap command.
 * Built with -DIDT3_C_MAPORDER (the reference body; check.py extracts the C region and names
 * it REGION). Generates the commands, runs them through the reference, logs every cvar write,
 * spawn and print, and writes the stream the Rust arm (drive.rs,
 * server::Server::operator_orders) reads. Both arms print the same log.
 *
 * usage: driver STREAM CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_QPATH 64
#define CVAR_SERVERINFO 0x0004
#define CVAR_USERINFO 0x0002
#define CVAR_LATCH 0x0020
typedef enum { GT_FFA, GT_TOURNAMENT, GT_SINGLE_PLAYER, GT_TEAM, GT_CTF } gametype_t;
typedef struct { int integer; } cvar_t;

static cvar_t gametype_, *sv_gametype = &gametype_;
static const char *argv_[2];
static int haveMap_;

static int Q_stricmpn( const char *s1, const char *s2, int n ) {
	int c1, c2;
	if ( s1 == NULL ) return s2 == NULL ? 0 : -1;
	if ( s2 == NULL ) return 1;
	do {
		c1 = *s1++; c2 = *s2++;
		if ( !n-- ) return 0;
		if ( c1 != c2 ) {
			if ( c1 >= 'a' && c1 <= 'z' ) c1 -= ( 'a' - 'A' );
			if ( c2 >= 'a' && c2 <= 'z' ) c2 -= ( 'a' - 'A' );
			if ( c1 != c2 ) return c1 < c2 ? -1 : 1;
		}
	} while ( c1 );
	return 0;
}
static int Q_stricmp( const char *s1, const char *s2 ) { return ( s1 && s2 ) ? Q_stricmpn( s1, s2, 99999 ) : -1; }
static void Q_strncpyz( char *d, const char *s, int n ) { strncpy( d, s, n ); d[n - 1] = 0; }
static void Com_sprintf( char *d, int n, const char *fmt, ... ) {
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( d, n, fmt, ap );
	va_end( ap );
}
static void Com_Printf( const char *fmt, ... ) {
	va_list ap;
	printf( "print: " );
	va_start( ap, fmt );
	vprintf( fmt, ap );
	va_end( ap );
}
static char *Cmd_Argv( int i ) { return (char *)argv_[i]; }
static int FS_ReadFile( const char *path, void **buf ) {
	printf( "read %s\n", path );
	return haveMap_ ? 1234 : -1;
}
static cvar_t *Cvar_Get( const char *name, const char *value, int flags ) {
	printf( "get %s %s %d\n", name, value, flags );
	return sv_gametype;
}
static void Cvar_SetValue( const char *name, float value ) { printf( "setvalue %s %g\n", name, value ); }
static void Cvar_SetLatched( const char *name, const char *value ) { printf( "setlatched %s %s\n", name, value ); }
static void Cvar_Set( const char *name, const char *value ) { printf( "set %s %s\n", name, value ); }
static void SV_SpawnServer( char *map, qboolean killBots ) { printf( "spawn %s %d\n", map, killBots ); }

#include REGION

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
#define PICK( set ) ( set[next32() % ( sizeof( set ) / sizeof( set[0] ) )] )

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
	static const char *words[] = { "map", "map", "devmap", "devmap", "spmap", "spmap", "spdevmap",
		"spdevmap", "MAP", "DevMap", "DEVMAP", "SPMAP", "SpDevMap", "sPdEvMaP", "sp", "SP", "s", "",
		"devmapx", "devma", "spdevma", "spdevmapx", "spx", "dev map", "devmap ", " devmap", "xspmap",
		"\xd3pmap", "devm\xc1p", "sp\x7f", "map_restart" };
	static const char *maps[] = { "oa_dm1", "aggressor", "", "q3dm17", "maps/x", "a b",
		"a_rather_long_map_name_that_runs_past_the_sixty_three_bytes_of_a_qpath_easily",
		"a_name_of_fifty_six_bytes_that_fits_without_the_suffix_" };
	int cases, c;
	FILE *stream;

	stream = fopen( argv[1], "w" );
	if ( !stream ) return 1;
	cases = argc > 2 ? atoi( argv[2] ) : 100;
	for ( c = 0; c < cases; c++ ) {
		argv_[0] = PICK( words );
		argv_[1] = PICK( maps );
		haveMap_ = next32() % 8 != 0;
		gametype_.integer = (int)( next32() % 9 ) - 1;
		if ( next32() % 3 == 0 ) gametype_.integer = GT_SINGLE_PLAYER;
		fprintf( stream, "case %d %d", haveMap_, gametype_.integer );
		write_hex( stream, argv_[0] );
		write_hex( stream, argv_[1] );
		fprintf( stream, "\n" );
		printf( "case %d: '%s' '%s' have %d gametype %d\n", c, argv_[0], argv_[1], haveMap_, gametype_.integer );
		SV_Map_f();
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
