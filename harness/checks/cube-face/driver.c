/* Cube faces: the C CubeFaceAxes of renderergl2/tr_main.c against the product's, which asks
   rust/render (idt3_rs_cube_face). check.py cuts the function out of tr_main.c twice into
   face.inc (c_CubeFaceAxes with IDT3_C_CUBEFACE, rust_CubeFaceAxes without).

   argv: fault rounds. Every side from -8 to 15 is asked with axes that hold a marker first,
   so a side that has no answer has to leave the marker alone, as C does. Compares bit for bit. */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

#include "face.inc"

int main( int argc, char **argv ) {
	int rounds = argc > 2 ? atoi( argv[2] ) : 1;
	int r, side, i, cases = 0, differences = 0, faces = 0, none = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( r = 0; r < rounds; r++ ) {
		for ( side = -8; side < 16; side++ ) {
			vec3_t a[3], b[3];
			for ( i = 0; i < 9; i++ ) { a[0][i] = b[0][i] = 100.0f + i + r; }
			c_CubeFaceAxes( side, a );
			rust_CubeFaceAxes( side, b );
			cases++;
			if ( side >= 0 && side < 6 ) faces++; else none++;
			if ( memcmp( a, b, sizeof( a ) ) ) {
				if ( ++differences <= 10 ) printf( "side %d differs\n", side );
			}
		}
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "sides with a face: %d\n", faces );
	printf( "sides without: %d\n", none );
	printf( "done\n" );
	return 0;
}
