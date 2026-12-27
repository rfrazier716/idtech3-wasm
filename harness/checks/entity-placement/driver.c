/* Entity placement, C arm: the C R_RotateForEntity (and myGlMultMatrix) of
   renderergl2/tr_main.c. check.py cuts the functions out of tr_main.c into place.inc
   (c_RotateForEntity with IDT3_C_PLACEMENT). The Rust arm is drive.rs, calling
   render::Entity::seen_from natively and applying the C shim's copy and sprite case
   (E5 re-root); check.py compares the lines bit for bit (NaN equal
   to NaN of any payload). Case generation is unchanged.

   argv: fault (unused here) cases. Prints one orientation per case, counts, "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;

#include "place.inc"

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

static void print_case( int c, const orientationr_t *a ) {
	char buf[1024];
	int pos = 0, i;
	const float *flat = (const float *)a;
	pos += sprintf( buf, "%d ", c );
	for ( i = 0; i < (int)( sizeof( *a ) / sizeof( float ) ); i++ )
		append_float( buf, &pos, flat[i] );
	buf[pos++] = '\n';
	buf[pos] = 0;
	fputs( buf, answerOut );
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	answerOut = argc > 3 ? fopen( argv[3], "w" ) : stdout;
	int c, i, scaled = 0, odds = 0, notModels = 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		trRefEntity_t ent;
		viewParms_t view;
		orientationr_t a;

		Com_Memset( &ent, 0, sizeof( ent ) );
		Com_Memset( &view, 0, sizeof( view ) );
		Com_Memset( &a, 0x5a, sizeof( a ) );
		ent.e.reType = k % 32 ? RT_MODEL : RT_SPRITE;
		notModels += ent.e.reType != RT_MODEL;
		for ( i = 0; i < 3; i++ ) ent.e.origin[i] = range( -4000, 4000 );
		for ( i = 0; i < 9; i++ ) ent.e.axis[ i / 3 ][ i % 3 ] = range( -1, 1 );
		if ( ( k >> 5 ) % 4 == 0 ) {	// scaled models
			ent.e.nonNormalizedAxes = qtrue;
			scaled++;
			if ( ( k >> 7 ) % 8 == 0 ) VectorClear( ent.e.axis[0] );
			else VectorScale( ent.e.axis[0], range( 0.1f, 8 ), ent.e.axis[0] );
		}
		if ( ( k >> 10 ) % 4 == 0 ) {	// the axes of a real model: unit and apart
			Com_Memset( ent.e.axis, 0, sizeof( ent.e.axis ) );
			ent.e.axis[0][ next32() % 3 ] = 1;
			ent.e.axis[1][ ( next32() % 2 ) ? 1 : 2 ] = 1;
			ent.e.axis[2][0] = 1;
		}
		for ( i = 0; i < 16; i++ ) view.world.modelMatrix[i] = range( -4, 4 );
		for ( i = 0; i < 3; i++ ) view.or.origin[i] = range( -4000, 4000 );
		if ( ( k >> 12 ) % 64 == 0 ) {
			odds++;
			switch ( next32() % 4 ) {
			case 0: ent.e.origin[ next32() % 3 ] = odd(); break;
			case 1: ent.e.axis[ next32() % 3 ][ next32() % 3 ] = odd(); break;
			case 2: view.world.modelMatrix[ next32() % 16 ] = odd(); break;
			default: view.or.origin[ next32() % 3 ] = odd(); break;
			}
		}

		c_RotateForEntity( &ent, &view, &a );
		print_case( c, &a );
	}
	fprintf( answerOut, "scaled, odd values, not models: %d %d %d\n", scaled, odds, notModels );
	fprintf( answerOut, "done\n" );
	if ( answerOut != stdout ) fclose( answerOut );
	return 0;
}
