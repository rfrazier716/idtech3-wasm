/* Far clip, C arm: the C R_SetFarClip of renderergl2/tr_main.c. check.py cuts the
   function out of tr_main.c into clip.inc (c_R_SetFarClip with IDT3_C_FARCLIP). The
   Rust arm is drive.rs, calling render::far_clip natively and applying the C shim's
   no-world case (E5 re-root); check.py compares the lines bit for
   bit (NaN equal to NaN of any payload). Case generation is unchanged.

   argv: fault (unused here) cases. Prints one zFar per case, counts, "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;

#include "clip.inc"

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

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, odds = 0, worlds = 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		float a;
		unsigned word;
		for ( i = 0; i < 3; i++ ) {
			float lo = range( -5000, 5000 ), hi = range( -5000, 5000 );
			if ( k & 1 ) { float t = lo; lo = hi; hi = t; }	/* low corner above the high one: still has to match */
			tr.viewParms.visBounds[0][i] = ( k & 2 ) ? lo : ( lo < hi ? lo : hi );
			tr.viewParms.visBounds[1][i] = ( k & 2 ) ? hi : ( lo < hi ? hi : lo );
			tr.viewParms.or.origin[i] = range( -6000, 6000 );
		}
		if ( ( k >> 2 ) % 32 == 0 ) {
			odds++;
			if ( next32() % 2 ) tr.viewParms.visBounds[ next32() % 2 ][ next32() % 3 ] = odd();
			else tr.viewParms.or.origin[ next32() % 3 ] = odd();
		}
		tr.refdef.rdflags = ( ( k >> 8 ) % 8 == 0 ) ? RDF_NOWORLDMODEL : 0;
		if ( !tr.refdef.rdflags ) worlds++;

		tr.viewParms.zFar = -7;
		c_R_SetFarClip();
		a = tr.viewParms.zFar;
		if ( a != a ) word = 0x7fc00000u;
		else memcpy( &word, &a, sizeof( word ) );
		printf( "%d %08x\n", c, word );
	}
	printf( "odd values: %d\n", odds );
	printf( "world views: %d\n", worlds );
	printf( "done\n" );
	return 0;
}
