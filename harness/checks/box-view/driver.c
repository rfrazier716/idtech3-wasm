/* Box view, C arm: the C R_SetupProjectionOrtho of renderergl2/tr_main.c. check.py
   cuts the function out of tr_main.c into ortho.inc (c_R_SetupProjectionOrtho with
   IDT3_C_ORTHO). The Rust arm is drive.rs, calling render::through_box natively and
   applying the C shim's plane type, sign bits and flag (E5 re-root);
   check.py compares the lines bit for bit. Case generation is unchanged.

   argv: fault (unused here) cases. Prints one line per case (matrix, flags, the five
   planes, and the bytes after the frustum, which must stay as filled), counts, "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;

#include "ortho.inc"

/* Answers go to the file named by argv[3] when check.py gives one: node
   queues stdout writes while the wasm runs, and 200,000 long lines
   would fill its heap before any of them drain. */
static FILE *answerOut;

static unsigned long long state = 0x9E3779B97F4A7C15ULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f };
	return v[ next32() % 8 ];
}

/* One case per line: the answer as concatenated hex float bits, with any NaN
   written as the same token, as the old in-module comparison treated NaN as
   equal to NaN of any payload. drive.rs prints the same line. */
static void append_word( char *buf, int *pos, unsigned word ) {
	static const char hex[] = "0123456789abcdef";
	int i;
	for ( i = 7; i >= 0; i-- ) buf[(*pos)++] = hex[( word >> ( i * 4 ) ) & 15];
}
static void append_float( char *buf, int *pos, float x ) {
	unsigned word;
	if ( x != x ) word = 0x7fc00000u;
	else memcpy( &word, &x, sizeof( word ) );
	append_word( buf, pos, word );
}

static void print_case( int c, const viewParms_t *a ) {
	char buf[1024];
	int pos = 0, i;
	unsigned words[5];
	pos += sprintf( buf, "%d ", c );
	for ( i = 0; i < 16; i++ ) append_float( buf, &pos, a->projectionMatrix[i] );
	append_word( buf, &pos, (unsigned)a->flags );
	for ( i = 0; i < 5; i++ ) {
		append_float( buf, &pos, a->frustum[i].normal[0] );
		append_float( buf, &pos, a->frustum[i].normal[1] );
		append_float( buf, &pos, a->frustum[i].normal[2] );
		append_float( buf, &pos, a->frustum[i].dist );
		append_word( buf, &pos, a->frustum[i].type );
		append_word( buf, &pos, a->frustum[i].signbits );
	}
	memcpy( words, &a->frustum[5], sizeof( words ) );	/* the sixth plane slot: untouched */
	for ( i = 0; i < 5; i++ ) append_word( buf, &pos, words[i] );
	buf[pos++] = '\n';
	buf[pos] = 0;
	fputs( buf, answerOut );
}

static void fill( viewParms_t *v ) {
	memset( v, 0x5a, sizeof( *v ) );
	v->flags = 0x10;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	answerOut = argc > 3 ? fopen( argv[3], "w" ) : stdout;
	int c, i, odds = 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec3_t bounds[2];
		viewParms_t a;
		float *flat = &bounds[0][0];

		fill( &a );
		for ( i = 0; i < 3; i++ ) {
			float lo = range( -3000, 3000 ), hi = range( -3000, 3000 );
			bounds[0][i] = ( k & 1 ) ? lo : ( lo < hi ? lo : hi );
			bounds[1][i] = ( k & 1 ) ? hi : ( lo < hi ? hi : lo );
			a.or.origin[i] = range( -6000, 6000 );
		}
		for ( i = 0; i < 9; i++ ) a.or.axis[i / 3][i % 3] = range( -1, 1 );
		if ( ( k >> 1 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 3 ) {
			case 0: flat[ next32() % 6 ] = odd(); break;
			case 1: a.or.axis[ next32() % 3 ][ next32() % 3 ] = odd(); break;
			default: a.or.origin[ next32() % 3 ] = odd(); break;
			}
		}
		c_R_SetupProjectionOrtho( &a, bounds );
		print_case( c, &a );
	}
	fprintf( answerOut, "odd values: %d\n", odds );
	fprintf( answerOut, "done\n" );
	if ( answerOut != stdout ) fclose( answerOut );
	return 0;
}
