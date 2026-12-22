/* Entity placement: the C R_RotateForEntity (and myGlMultMatrix) of renderergl2/tr_main.c
   against the product's, which asks rust/render (idt3_rs_entity_seat). check.py cuts the
   function out of tr_main.c twice into place.inc (c_RotateForEntity with IDT3_C_PLACEMENT,
   rust_RotateForEntity without) and builds this with emcc.

   argv: fault cases. Prints differences, counts, and "done". Results compare bit for bit
   (NaN equal to NaN of any payload). */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
int	hostFault;

#include "place.inc"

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

static int same( const float *a, const float *b, int n ) {
	int i;
	for ( i = 0; i < n; i++ ) {
		if ( a[i] != a[i] && b[i] != b[i] ) continue;
		if ( memcmp( &a[i], &b[i], sizeof( float ) ) ) return 0;
	}
	return 1;
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, differences = 0, scaled = 0, odds = 0, notModels = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		trRefEntity_t ent;
		viewParms_t view;
		orientationr_t a, b;

		Com_Memset( &ent, 0, sizeof( ent ) );
		Com_Memset( &view, 0, sizeof( view ) );
		Com_Memset( &a, 0x5a, sizeof( a ) );
		Com_Memset( &b, 0x5a, sizeof( b ) );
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
		rust_RotateForEntity( &ent, &view, &b );
		if ( !same( (float *)&a, (float *)&b, sizeof( a ) / sizeof( float ) ) ) {
			if ( ++differences <= 10 )
				printf( "case %d: %s scaled %d: matrices differ\n", c, ent.e.reType == RT_MODEL ? "model" : "sprite",
					ent.e.nonNormalizedAxes );
		}
	}
	printf( "%d cases, %d differences\n", cases, differences );
	printf( "scaled, odd values, not models: %d %d %d\n", scaled, odds, notModels );
	printf( "done\n" );
	return 0;
}
