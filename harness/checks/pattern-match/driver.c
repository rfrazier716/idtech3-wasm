/*
 * Name patterns: what Com_Filter (cvarlist, cmdlist) and Com_FilterPath
 * (directory listings) answer. Built once with the reference bodies of
 * common.c (IDT3_C_PATTERN) and once with the product's, which ask rust/vfs
 * through idt3_rs_pattern_matches. check.py extracts the region and chooses
 * the side. Every answer has to be equal.
 *
 * usage: driver FAULT CASES
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <ctype.h>

#define MAX_TOKEN_CHARS 1024
#define MAX_QPATH       64
#define qtrue  1
#define qfalse 0

int hostFault;

#include IMPL

static unsigned seed = 1;
static unsigned next( void ) {
	seed = seed * 1103515245u + 12345u;
	return seed >> 8;
}

static const char letters[] = "aAbBcCxX0.-_[]!";
static const char seps[] = "/\\:";

static char *chars( char *o, int n, int pattern ) {
	while ( n-- > 0 ) {
		unsigned r = next() % 30;
		if ( r < 3 ) *o++ = seps[next() % 3];
		else if ( r == 3 ) *o++ = (char)( 0x80 + next() % 127 );
		else if ( pattern && r < 7 ) *o++ = '*';
		else if ( pattern && r < 10 ) *o++ = '?';
		else if ( pattern && r < 12 ) { *o++ = '['; *o++ = letters[next() % 5]; *o++ = '-'; *o++ = letters[next() % 5]; *o++ = ']'; }
		else if ( pattern && r == 12 ) { *o++ = '['; *o++ = '['; }
		else if ( pattern && r == 13 ) *o++ = ']';
		else *o++ = letters[next() % ( pattern ? sizeof( letters ) - 1 : 10 )];
	}
	return o;
}

static int len( void ) {
	switch ( next() % 6 ) {
	case 0: return 0;
	case 1: return 55 + next() % 25;		/* around the 63 byte cut */
	default: return 1 + next() % 10;
	}
}

static char filter[2048], name[2048];

/* Com_FilterPath copies both texts into buffers it leaves unterminated beyond the copy,
   so a pattern with an unclosed set reads whatever the stack holds. The reference is
   therefore the same two steps with buffers cleared first: copy as FilterPath does, then
   Com_Filter. The product asks rust/vfs for the path itself. */
static int path( char *f, char *n ) {
#ifdef IDT3_C_PATTERN
	char nf[MAX_QPATH + 1], nn[MAX_QPATH + 1];
	int i;

	memset( nf, 0, sizeof( nf ) );
	memset( nn, 0, sizeof( nn ) );
	for ( i = 0; i < MAX_QPATH - 1 && f[i]; i++ ) nf[i] = ( f[i] == '\\' || f[i] == ':' ) ? '/' : f[i];
	for ( i = 0; i < MAX_QPATH - 1 && n[i]; i++ ) nn[i] = ( n[i] == '\\' || n[i] == ':' ) ? '/' : n[i];
	return Com_Filter( nf, nn, qfalse );
#else
	return Com_FilterPath( f, n, qfalse );
#endif
}

static void show( int i ) {
	/* The name is followed by zeros, so what both read past its end agrees. */
	printf( "%d %d\n", Com_Filter( filter, name, qfalse ), path( filter, name ) );
	(void)i;
}

int main( int argc, char **argv ) {
	static const char *fixed[][2] = {
		{ "", "" }, { "*", "" }, { "?", "" }, { "[a]", "" }, { "[a-c]", "b" }, { "[a-c]x", "bx" },
		{ "cl_*", "CL_maxpackets" }, { "*.bsp", "maps/oa_dm6.bsp" }, { "maps\\*", "maps/x" },
		{ "a:b", "a/b" }, { "[[a]", "a" }, { "[[", "[" }, { "[a-]", "-" }, { "[a-]]", "b]" },
		{ "[]]", "]" }, { "[]", "" }, { "[a", "a" }, { "*a*b", "xaxb" }, { "*aab", "aacaa" },
		{ "a?", "a" }, { "?a", "ba" }, { "*?*", "" }, { "**", "" }, { "[\x80-a]", "" },
	};
	int cases, i;

	hostFault = atoi( argv[1] );
	cases = atoi( argv[2] );
	for ( i = 0; i < (int)( sizeof( fixed ) / sizeof( fixed[0] ) ); i++ ) {
		memset( filter, 0, sizeof( filter ) );
		memset( name, 0, sizeof( name ) );
		strcpy( filter, fixed[i][0] );
		strcpy( name, fixed[i][1] );
		show( i );
	}
	for ( i = 0; i < cases; i++ ) {
		char *o;
		memset( filter, 0, sizeof( filter ) );
		memset( name, 0, sizeof( name ) );
		chars( name, len(), 0 );
		if ( next() % 2 ) {
			/* a pattern grown from the name: some letters kept, some wild, some cut */
			char *p = filter;
			for ( o = name; *o && p < filter + 400; o++ ) {
				unsigned r = next() % 12;
				if ( r == 0 ) *p++ = '?';
				else if ( r == 1 ) { *p++ = '*'; }
				else if ( r == 2 ) { p = chars( p, 1, 1 ); }
				else if ( r == 3 && next() % 20 == 0 ) break;
				else *p++ = *o;
			}
			if ( next() % 3 == 0 ) *p++ = '*';
			if ( next() % 6 == 0 ) { *p++ = '['; *p++ = *name; *p++ = '-'; *p++ = 'z'; *p++ = ']'; }
		} else {
			chars( filter, len(), 1 );
		}
		show( i );
	}
	printf( "done\n" );
	return 0;
}
