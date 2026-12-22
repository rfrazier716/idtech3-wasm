// Runs the real DeformText of tr_shade_calc.c (extracted by check.py into
// text_c.inc) on seeded sign surfaces and texts, and prints, as bit patterns,
// each input and every quad it hands to RB_AddQuadStampExt.
#include "stand_in.h"

shaderCommands_t tess;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.000001f * scale;
	if ( ( k & 15 ) == 0 ) v = 0;
	if ( ( k & 15 ) == 1 ) v = -0.0f;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

void RB_AddQuadStampExt( vec3_t origin, vec3_t left, vec3_t up, float color[4], float s1, float t1, float s2, float t2 ) {
	int j;
	printf( " =" );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( origin[j] ) );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( left[j] ) );
	for ( j = 0; j < 3; j++ ) printf( " %08x", bits( up[j] ) );
	for ( j = 0; j < 4; j++ ) printf( " %08x", bits( color[j] ) );
	printf( " %08x %08x %08x %08x", bits( s1 ), bits( t1 ), bits( s2 ), bits( t2 ) );
	tess.numVertexes += 4;
	tess.numIndexes += 6;
}

#include "text_c.inc"

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static const char *fixed[] = { "", " ", "Hello, world", "  two  spaces  ", "0123456789abcdef0123456789abcdef", "x" };
	char text[64];
	int q, i, j, len;
	vec3_t n;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		float scale = ( k & 3 ) == 0 ? 1 : ( k & 3 ) == 1 ? 64 : 8000;
		if ( ( k & 4 ) == 0 ) {
			// an upright sign: a rectangle in a vertical plane
			float x = pick( 4000 ), y = pick( 4000 ), z = pick( 4000 ), w = pick( scale ), h = pick( scale );
			float c = pick( 1 ), s = pick( 1 );
			float ex = c * w, ey = s * w;
			float pts[4][3] = { { x, y, z }, { x + ex, y + ey, z }, { x + ex, y + ey, z + h }, { x, y, z + h } };
			for ( i = 0; i < 4; i++ )
				for ( j = 0; j < 3; j++ ) tess.xyz[i][j] = pts[i][j];
		} else {
			for ( i = 0; i < 4; i++ )
				for ( j = 0; j < 3; j++ ) tess.xyz[i][j] = pick( scale );
		}
		for ( i = 0; i < 4; i++ ) tess.xyz[i][3] = pick( 1 );
		for ( j = 0; j < 3; j++ ) tess.normal[0][j] = (int16_t)( ( k & 8 ) ? next32() : ( next32() % 3 == 0 ? 32767 : 0 ) );
		if ( k & 16 ) {
			strcpy( text, fixed[next32() % 6] );
		} else {
			len = next32() % 33;
			for ( i = 0; i < len; i++ ) {
				uint32_t b = next32();
				text[i] = (char)( ( b & 3 ) == 0 ? ' ' : ( b & 3 ) == 1 ? 0x20 + ( b >> 8 ) % 95 : 1 + ( b >> 8 ) % 255 );
			}
			text[len] = 0;
		}
		tess.numVertexes = 4;
		tess.numIndexes = 6;
		R_VaoUnpackNormal( n, tess.normal[0] );
		len = strlen( text );
		printf( "q" );
		for ( i = 0; i < 4; i++ )
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( tess.xyz[i][j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( n[j] ) );
		printf( " %d", len );
		for ( i = 0; i < len; i++ ) printf( " %02x", (unsigned char)text[i] );
		DeformText( text );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
