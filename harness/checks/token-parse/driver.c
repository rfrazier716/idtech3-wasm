// Runs the real COM_ParseExt of q_shared.c (the C body, extracted by check.py
// into parse_c.inc) over seeded texts and prints, per call, the token, where
// reading goes on, and the line counters. Build with -funsigned-char: the
// wasm reference has unsigned chars.
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <stdlib.h>

typedef enum { qfalse, qtrue } qboolean;
#define MAX_TOKEN_CHARS 1024
static char com_token[MAX_TOKEN_CHARS];
static int com_lines;
static int com_tokenline;
#include "parse_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}

static const char *pieces[] = {
	"a", "bc", "{", "}", "map", "\"quoted text\"", "\"\"", " ", "  ", "\t", "\n", "\n", "\r\n", "\r",
	"//", "// c\n", "/*", "*/", "/* x\ny */", "/", "*", "\"", "\"a\nb\"", "\x01", "\x7f", "\x80", "\xe9t\xe9",
	"\xff", "$1.5", "1.0", "-3", "textures/base/x", "/\"", "*/*", "//*", "/*/",
};

int main( int argc, char **argv ) {
	state = strtoull( argv[1], 0, 10 );
	int texts = atoi( argv[2] );
	static char text[8192];
	for ( int t = 0; t < texts; t++ ) {
		int len = 0, n = next32() % 40;
		int longrun = ( next32() % 12 ) == 0;
		for ( int i = 0; i < n; i++ ) {
			const char *p = pieces[next32() % ( sizeof pieces / sizeof *pieces )];
			if ( len + (int) strlen( p ) > 3000 ) break;
			memcpy( text + len, p, strlen( p ) );
			len += strlen( p );
		}
		if ( longrun ) {
			int k = 1000 + next32() % 200;
			char c = ( next32() & 1 ) ? 'x' : '"';
			if ( c == '"' ) text[len++] = '"';
			memset( text + len, 'q', k );
			len += k;
			if ( c == '"' && ( next32() & 1 ) ) text[len++] = '"';
		}
		text[len] = 0;
		com_lines = 1 + ( next32() % 4 == 0 ? next32() % 100 : 0 );
		com_tokenline = 0;
		printf( "t %d ", com_lines );
		for ( int i = 0; i < len; i++ ) printf( "%02x", (unsigned char) text[i] );
		printf( "%s\n", len ? "" : "-" );
		char *p = text;
		for ( int call = 0; call < 400; call++ ) {
			int allow = next32() % 3 != 0;
			char *tok = COM_ParseExt( &p, allow );
			int tl = (int) strlen( tok );
			printf( "c %d ", allow );
			for ( int i = 0; i < tl; i++ ) printf( "%02x", (unsigned char) tok[i] );
			printf( "%s %ld %d %d\n", tl ? "" : "-", p ? (long)( p - text ) : -1L, com_lines, com_tokenline );
			if ( !p || p - text > len ) break;
		}
	}
	return 0;
}
