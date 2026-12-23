/*
 * Console chat: what the operator's say, tell and sayto speak (SV_ConSay_f, SV_ConTell_f,
 * SV_ConSayto_f). Built once around the reference bodies (IDT3_C_CONSAY in sv_ccmds.c) and
 * once around the product's, which ask rust/server through idt3_rs_sv_console_line and
 * idt3_rs_sv_sayto_seat. check.py extracts both; IMPL names the one to include. The console,
 * the commands sent to players and who they were sent to have to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>
#include <ctype.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_STRING_CHARS 1024
#define MAX_CLIENTS 16
#define MAX_NAME_LENGTH 32
#define Q_COLOR_ESCAPE '^'
typedef struct { int state; char name[MAX_NAME_LENGTH]; } client_t;

static client_t clients[MAX_CLIENTS];
static struct { client_t *clients; } svs = { clients };
static struct { int integer; } running, maxclients,
	*com_sv_running = &running, *sv_maxclients = &maxclients;

int hostFault;
static char log_[262144];
static int argc_;
static char argv1[64], argsText[1100], restText[1100], scratch[1100];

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
static char *Cmd_Args( void ) { strcpy( scratch, argsText ); return scratch; }
static char *Cmd_ArgsFrom( int i ) { strcpy( scratch, restText ); return scratch; }
static void SV_SendServerCommand( client_t *cl, const char *fmt, ... ) {
	char buf[1100];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( buf, sizeof( buf ), fmt, ap );
	va_end( ap );
	Com_Printf( "to %d: %s\n", cl ? (int)( cl - clients ) : -1, buf );
}
static client_t *SV_GetPlayerByNum( void ) {
	const char *s = argv1;
	int n = atoi( s );
	if ( n >= 0 && n < maxclients.integer && clients[n].state ) return &clients[n];
	Com_Printf( "no such client %s\n", s );
	return NULL;
}
static void Com_FieldStringToPlayerName( char *name, int len, const char *raw ) {
	strncpy( name, raw, len - 1 );
	name[len - 1] = 0;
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

#include IMPL

static unsigned long long state = 0x9e3779b97f4a7c15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static int chance( int percent ) { return (int)( next32() % 100 ) < percent; }
static const char *pick( const char **set, int n ) { return set[next32() % n]; }

static void make_name( char *name, size_t size ) {
	static const char *bits[] = { "a", "Grunt", "^1", "^7", "^", "^^", "^-", "^\xe9", "\xe9", " ", "Sarge",
		"^a", "^Z", "^0", "0123456789", "x^", "\x01" };
	int n = 1 + (int)( next32() % 6 ), i;
	name[0] = 0;
	for ( i = 0; i < n; i++ ) strncat( name, pick( bits, 17 ), size - strlen( name ) - 1 );
}

static void make_words( char *words, size_t size ) {
	static const char *bits[] = { "hello", " ", "\"", "\"\"", "^1red", "a", "%s %d", "\\", "\xe9", "x y z",
		"say \"quoted\"", "0123456789" };
	int n = (int)( next32() % 7 ), i;
	words[0] = 0;
	if ( chance( 50 ) ) strcat( words, "\"" );
	for ( i = 0; i < n; i++ ) strncat( words, pick( bits, 12 ), size - strlen( words ) - 1 );
	if ( chance( 50 ) ) strcat( words, "\"" );
	if ( chance( 3 ) ) {	/* long, still within what the console can hold */
		while ( strlen( words ) < 900 ) strcat( words, "abcdefghij" );
	}
}

/* the plain name of seat i, to be asked for by its owner: case and color varied */
static void ask_for( char *dest, const char *name ) {
	char plain[MAX_NAME_LENGTH];
	int i;
	Q_strncpyz( plain, name, sizeof( plain ) );
	Q_CleanStr( plain );
	for ( i = 0; plain[i]; i++ ) if ( chance( 40 ) ) plain[i] = (char)( isupper( (unsigned char)plain[i] ) ? tolower( (unsigned char)plain[i] ) : toupper( (unsigned char)plain[i] ) );
	strcpy( dest, plain );
}

int main( int argc, char **argv ) {
	int cases, c, i;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	cases = argc > 2 ? atoi( argv[2] ) : 2000;
	for ( c = 0; c < cases; c++ ) {
		running.integer = !chance( 5 );
		maxclients.integer = 1 + (int)( next32() % MAX_CLIENTS );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			memset( &clients[i], 0, sizeof( clients[i] ) );
			clients[i].state = (int)( next32() % 5 );
			make_name( clients[i].name, sizeof( clients[i].name ) );
		}
		argc_ = (int)( next32() % 5 );
		make_words( argsText, sizeof( argsText ) );
		make_words( restText, sizeof( restText ) );
		if ( chance( 60 ) ) {
			ask_for( argv1, clients[next32() % MAX_CLIENTS].name );
		} else if ( chance( 50 ) ) {
			sprintf( argv1, "%u", next32() % 20 );
		} else {
			make_name( argv1, sizeof( argv1 ) );
		}
		log_[0] = 0;
		switch ( next32() % 3 ) {
		case 0: SV_ConSay_f(); break;
		case 1: SV_ConTell_f(); break;
		default: SV_ConSayto_f(); break;
		}
		printf( "%d:\n%s", c, log_ );
	}
	printf( "done\n" );
	return 0;
}
