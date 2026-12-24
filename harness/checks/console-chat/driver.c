/*
 * Console chat: what the operator's say, tell and sayto speak (SV_ConSay_f, SV_ConTell_f,
 * SV_ConSayto_f). Built around the reference bodies (IDT3_C_CONSAY in sv_ccmds.c,
 * extracted by check.py; IMPL names them). It generates the commands from a fixed seed,
 * prints the reference console and the commands sent seat by seat, and writes each case
 * to the stream the Rust arm (drive.rs, over rust/server's operator composition) reads.
 * The console, the commands sent to players and who they were sent to have to be equal.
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
#define MAX_NAME_LENGTH 32
#define Q_COLOR_ESCAPE '^'
typedef struct { int state; char name[MAX_NAME_LENGTH]; } client_t;

static client_t clients[MAX_CLIENTS];
static struct { client_t *clients; } svs = { clients };
static struct { int integer; } running, maxclients,
	*com_sv_running = &running, *sv_maxclients = &maxclients;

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
	/* SV_SendServerCommand (sv_main.c): a composed command longer than
	 * 1022 bytes is not sent at all; a NULL client broadcasts to every
	 * seat under the limit in order. */
	char buf[1100];
	va_list ap;
	int j;
	va_start( ap, fmt );
	vsnprintf( buf, sizeof( buf ), fmt, ap );
	va_end( ap );
	if ( strlen( buf ) > 1022 ) return;
	if ( cl ) {
		Com_Printf( "to %d: %s\n", (int)( cl - clients ), buf );
		return;
	}
	for ( j = 0; j < maxclients.integer; j++ ) {
		Com_Printf( "to %d: %s\n", j, buf );
	}
}
static int wrapping_atoi( const char *s ) {
	/* The product's atoi wraps at 32 bits (the wasm libc); native glibc
	 * atoi clamps through strtol. */
	int n = 0, sign = 1;
	while ( *s == ' ' || *s == '\t' || *s == '\n' ) s++;
	if ( *s == '-' ) { sign = -1; s++; }
	else if ( *s == '+' ) s++;
	for ( ; *s >= '0' && *s <= '9'; s++ ) n = n * 10 + (*s - '0');
	return sign * n;
}
static client_t *SV_GetPlayerByNum( void ) {
	/* SV_GetPlayerByNum (sv_ccmds.c), word for word. */
	const char *s = argv1;
	int i, idnum;
	if ( !running.integer ) return NULL;
	if ( argc_ < 2 ) {
		Com_Printf( "No player specified.\n" );
		return NULL;
	}
	for ( i = 0; s[i]; i++ ) {
		if ( s[i] < '0' || s[i] > '9' ) {
			Com_Printf( "Bad slot number: %s\n", s );
			return NULL;
		}
	}
	idnum = wrapping_atoi( s );
	if ( idnum < 0 || idnum >= maxclients.integer ) {
		Com_Printf( "Bad client slot: %i\n", idnum );
		return NULL;
	}
	if ( !clients[idnum].state ) {
		Com_Printf( "Client %i is not active\n", idnum );
		return NULL;
	}
	return &clients[idnum];
}
static int hex_str_to_int( const char *str ) {
	/* Com_HexStrToInt (q_shared.c). */
	int i, n = 0, len;
	if ( !( str[0] == '0' && str[1] == 'x' && str[2] ) ) return -1;
	len = (int)strlen( str );
	for ( i = 2; i < len; i++ ) {
		char digit = (char)tolower( (unsigned char)str[i] );
		n *= 16;
		if ( digit >= '0' && digit <= '9' ) digit = (char)( digit - '0' );
		else if ( digit >= 'a' && digit <= 'f' ) digit = (char)( digit - 'a' + 10 );
		else return -1;
		n += digit;
	}
	return n;
}
static void Com_FieldStringToPlayerName( char *name, int length, const char *rawname ) {
	/* Com_FieldStringToPlayerName (common.c), word for word. */
	char hex[5];
	int i, ch;
	for ( i = 0; *rawname && i + 1 <= length; rawname++, i++ ) {
		if ( *rawname == '\\' ) {
			strncpy( hex, rawname + 1, sizeof( hex ) - 1 );
			hex[sizeof( hex ) - 1] = 0;
			ch = hex_str_to_int( hex );
			if ( ch > -1 ) {
				name[i] = (char)ch;
				rawname += 4;
			} else {
				name[i] = *rawname;
			}
		} else {
			name[i] = *rawname;
		}
	}
	name[i] = '\0';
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

static void make_words( char *words, size_t size, int long_to ) {
	static const char *bits[] = { "hello", " ", "\"", "\"\"", "^1red", "a", "%s %d", "\\", "\xe9", "x y z",
		"say \"quoted\"", "0123456789" };
	int n = (int)( next32() % 7 ), i;
	words[0] = 0;
	if ( chance( 50 ) ) strcat( words, "\"" );
	for ( i = 0; i < n; i++ ) strncat( words, pick( bits, 12 ), size - strlen( words ) - 1 );
	if ( chance( 50 ) ) strcat( words, "\"" );
	if ( chance( 3 ) ) {	/* long; say words reach past the send limit */
		while ( (int)strlen( words ) < long_to ) strcat( words, "abcdefghij" );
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

static void write_hex( FILE *stream, const char *text ) {
	const unsigned char *s = (const unsigned char *)text;
	if ( !*s ) {
		fputs( "-", stream );
		return;
	}
	for ( ; *s; s++ ) fprintf( stream, "%02x", *s );
}

int main( int argc, char **argv ) {
	int cases, c, i, command;
	FILE *stream = fopen( argv[1], "w" );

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
		make_words( argsText, sizeof( argsText ), 1005 );
		make_words( restText, sizeof( restText ), 900 );
		if ( chance( 60 ) ) {
			ask_for( argv1, clients[next32() % MAX_CLIENTS].name );
		} else if ( chance( 50 ) ) {
			sprintf( argv1, "%u", next32() % 20 );
		} else {
			make_name( argv1, sizeof( argv1 ) );
		}
		command = (int)( next32() % 3 );
		fprintf( stream, "case %d %d %d %d ", running.integer, maxclients.integer, argc_, command );
		write_hex( stream, argv1 );
		fputc( ' ', stream );
		write_hex( stream, argsText );
		fputc( ' ', stream );
		write_hex( stream, restText );
		fputc( '\n', stream );
		for ( i = 0; i < MAX_CLIENTS; i++ ) {
			fprintf( stream, "seat %d ", clients[i].state );
			write_hex( stream, clients[i].name );
			fputc( '\n', stream );
		}
		log_[0] = 0;
		switch ( command ) {
		case 0: SV_ConSay_f(); break;
		case 1: SV_ConTell_f(); break;
		default: SV_ConSayto_f(); break;
		}
		printf( "%d:\n%s", c, log_ );
	}
	fclose( stream );
	printf( "done\n" );
	return 0;
}
