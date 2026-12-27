/* Flare sight, C arm: the C R_FlareSighting of renderergl2/tr_flares.c
   (IDT3_C_FLARE, with R_TransformModelToClip and R_TransformClipToWindow).
   check.py cuts the function and the two helpers out of the sources into
   sight.inc. The Rust arm is drive.rs, calling rust/render natively with
   the same case generation.

   argv: fault cases (fault is for the Rust arm; the C arm ignores it).
   Prints one line per case (answer and the four numbers as float bits,
   NaN as "nan" whatever its payload, the sentinel when not wanted),
   then counts and "done". */
#include "renderergl2/tr_local.h"

trGlobals_t	tr;
refimport_t	ri;
backEndState_t	backEnd;
shaderCommands_t	tess;
int	hostFault;

#include "sight.inc"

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

static void printFloat( float f ) {
	unsigned bits;
	if ( f != f ) {
		printf( " nan" );
		return;
	}
	memcpy( &bits, &f, sizeof( bits ) );
	printf( " %08x", bits );
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 200000;
	int c, i, odds = 0, seen = 0, behind = 0;
	hostFault = argc > 1 ? atoi( argv[1] ) : 0;

	for ( c = 0; c < cases; c++ ) {
		unsigned k = next32();
		vec3_t point, normal;
		float a[4], *m = backEnd.or.modelMatrix, *p = backEnd.viewParms.projectionMatrix;
		int ra;
		/* two to three of four cases are seen: a view looking down -x from 'viewer' */
		memset( a, 0x11, sizeof( a ) );
		for ( i = 0; i < 16; i++ ) {
			m[i] = ( i % 5 == 0 ) ? 1.0f : range( -0.1f, 0.1f );
			p[i] = ( i % 5 == 0 ) ? range( 0.5f, 2.0f ) : range( -0.3f, 0.3f );
		}
		m[12] = range( -50, 50 ); m[13] = range( -50, 50 ); m[14] = range( -50, 50 );
		p[11] = ( k & 2 ) ? 1.0f : range( -1.2f, 1.2f );	/* w from eye z */
		p[15] = ( k & 4 ) ? range( 1.0f, 40.0f ) : range( -2.0f, 2.0f );
		for ( i = 0; i < 3; i++ ) {
			point[i] = range( -40, 40 );
			normal[i] = range( -1, 1 );
			backEnd.viewParms.or.origin[i] = range( -40, 40 );
		}
		backEnd.viewParms.viewportX = next32() % 64;
		backEnd.viewParms.viewportY = next32() % 64;
		backEnd.viewParms.viewportWidth = 1 + next32() % 2000;
		backEnd.viewParms.viewportHeight = 1 + next32() % 1200;
		if ( ( k & 24 ) == 0 ) normal[0] = normal[1] = normal[2] = 0;	/* no facing */
		if ( ( k >> 5 ) % 32 == 0 ) {
			odds++;
			switch ( next32() % 5 ) {
			case 0: point[ next32() % 3 ] = odd(); break;
			case 1: normal[ next32() % 3 ] = odd(); break;
			case 2: m[ next32() % 16 ] = odd(); break;
			case 3: p[ next32() % 16 ] = odd(); break;
			default: backEnd.viewParms.or.origin[ next32() % 3 ] = odd(); break;
			}
		}

		ra = c_R_FlareSighting( point, ( k & 32 ) ? NULL : normal, a );
		seen += ra;
		if ( !ra ) behind++;
		printf( "%d %d", c, ra );
		for ( i = 0; i < 4; i++ ) printFloat( a[i] );
		printf( "\n" );
	}
	printf( "odd values: %d\n", odds );
	printf( "seen: %d, not wanted: %d\n", seen, behind );
	printf( "done\n" );
	return 0;
}
