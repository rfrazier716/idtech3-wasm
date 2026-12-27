/* Cube faces, C arm: the C CubeFaceAxes of renderergl2/tr_main.c. check.py cuts the
   function out of tr_main.c into face.inc (c_CubeFaceAxes with IDT3_C_CUBEFACE). The
   Rust arm is drive.rs, calling render::cube_face natively (E5 re-root);
   check.py compares the lines bit for bit. Case generation is unchanged.

   argv: fault (unused here) rounds. Every side from -8 to 15 is asked with axes that
   hold a marker first, so a side that has no answer has to leave the marker alone,
   as C does. */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;

#include "face.inc"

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

int main( int argc, char **argv ) {
	int rounds = argc > 2 ? atoi( argv[2] ) : 1;
	int r, side, i, faces = 0, none = 0;

	for ( r = 0; r < rounds; r++ ) {
		for ( side = -8; side < 16; side++ ) {
			vec3_t a[3];
			char buf[256];
			int pos = 0;
			for ( i = 0; i < 9; i++ ) { a[0][i] = 100.0f + i + r; }
			c_CubeFaceAxes( side, a );
			if ( side >= 0 && side < 6 ) faces++; else none++;
			pos += sprintf( buf, "%d %d ", r, side );
			for ( i = 0; i < 9; i++ ) append_float( buf, &pos, a[0][i] );
			buf[pos++] = '\n';
			buf[pos] = 0;
			fputs( buf, stdout );
		}
	}
	printf( "sides with a face: %d\n", faces );
	printf( "sides without: %d\n", none );
	printf( "done\n" );
	return 0;
}
