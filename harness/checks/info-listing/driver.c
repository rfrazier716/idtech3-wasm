/*
 * Info listing, C arm: what the console prints when an info string is
 * listed for the operator (Info_Print, behind serverinfo, systeminfo,
 * dumpuser and clientinfo). Built around the reference body (the
 * IDT3_C_INFOPRINT body of common.c); check.py extracts it and IMPL
 * names the file to include. The Rust arm is drive.rs, calling
 * rust/netcode natively with the same case generation. Every printed
 * byte has to be equal.
 *
 * usage: driver FAULT CASES (fault is for the Rust arm; the C arm
 * ignores it)
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

#define BIG_INFO_STRING 8192
#define BIG_INFO_KEY    8192
#define BIG_INFO_VALUE  8192
#define MAXPRINTMSG     4096
#define Com_Memset memset

int hostFault;

/* common.c's Com_Printf formats into a MAXPRINTMSG buffer, so each call is cut there.
   High bytes print as \xNN escapes (keys and values hold no backslash, so the
   encoding is one to one): node would otherwise mangle them in the C arm's
   stdout, and the native Rust arm prints the same escapes. */
static void Com_Printf( const char *fmt, ... ) {
	char msg[MAXPRINTMSG];
	const unsigned char *o;
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( msg, sizeof( msg ), fmt, ap );
	va_end( ap );
	for ( o = (const unsigned char *)msg; *o; o++ ) {
		if ( *o >= 0x80 ) printf( "\\x%02x", *o );
		else putchar( *o );
	}
}

#include IMPL

static unsigned seed = 1;
static unsigned next( void ) {
	seed = seed * 1103515245u + 12345u;
	return seed >> 8;
}

/* A word of `n` letters: mostly plain, some spaces, carets and high bytes. */
static char *word( char *o, int n ) {
	static const char plain[] = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.";
	while ( n-- > 0 ) {
		unsigned r = next() % 40;
		*o++ = r == 0 ? ' ' : r == 1 ? '^' : r == 2 ? (char)( 0x80 + next() % 127 )
			: plain[next() % ( sizeof( plain ) - 1 )];
	}
	return o;
}

/* Lengths that matter: around the 20-column pad, empty, and long. */
static int length( void ) {
	switch ( next() % 8 ) {
	case 0: return 0;
	case 1: return 18 + next() % 5;
	case 2: return 1 + next() % 6;
	case 3: return 100 + next() % 400;
	case 4: if ( next() % 6 == 0 ) return 4000 + next() % 2000; /* past MAXPRINTMSG */
	default: return 3 + next() % 15;
	}
}

static void make( char *s, int cap ) {
	char *o = s, *end = s + cap - 1;
	int pairs = next() % 12;
	if ( next() % 4 ) *o++ = '\\';
	if ( next() % 10 == 0 ) *o++ = '\\';			/* doubled at the front */
	while ( pairs-- > 0 && o < end - 1 ) {
		int k = length(), v = length();
		if ( o + k + v + 2 >= end ) break;
		o = word( o, k );
		*o++ = '\\';
		o = word( o, v );
		if ( pairs || next() % 3 == 0 ) *o++ = '\\';	/* trailing separator */
		if ( next() % 15 == 0 && o < end ) *o++ = '\\';	/* doubled separator */
	}
	if ( next() % 4 == 0 ) {				/* dangling key */
		int k = length() % 40;
		if ( o + k < end ) o = word( o, k );
	}
	*o = 0;
}

int main( int argc, char **argv ) {
	static char s[BIG_INFO_STRING];
	static const char *fixed[] = { "", "\\", "\\\\", "a", "\\a", "\\a\\", "a\\b", "\\a\\b\\",
		"\\a\\b\\\\", "\\\\a\\b", "\\a\\b\\c", "\\abcdefghijklmnopqrst\\v",
		"\\abcdefghijklmnopqrs\\v", "\\\\\\\\\\" };
	int cases, i;

	hostFault = atoi( argv[1] );
	cases = atoi( argv[2] );
	for ( i = 0; i < (int)( sizeof( fixed ) / sizeof( fixed[0] ) ); i++ ) {
		printf( "== %d\n", i );
		Info_Print( fixed[i] );
	}
	for ( i = 0; i < cases; i++ ) {
		make( s, ( next() % 3 ) ? 1024 : BIG_INFO_STRING );
		printf( "== case %d\n", i );
		Info_Print( s );
	}
	printf( "done\n" );
	return 0;
}
