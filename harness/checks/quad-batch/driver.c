// Runs the real RB_AddQuadStampExt and RB_SurfacePolychain of tr_surface.c
// (with R_VaoPackNormal and R_VaoPackColor of tr_vbo.c; extracted by check.py
// into quad_c.inc) on seeded quads and polygons appended to a batch full of
// stale values, and prints, as bit patterns: the input, the batch tail before
// (one slot past the new geometry in every column) and after.
#include "stand_in.h"

tess_t tess;
backEndState_t backEnd;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( void ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.0137f;
	if ( ( k & 15 ) == 0 ) v = 0;
	if ( ( k & 15 ) == 1 ) v = -0.0f;
	return v;
}
// A unit-range value: a direction component or a color channel.
static float unit( int signedRange ) {
	uint32_t k = next32();
	float v = ( next32() % 1000001 ) / 1000000.0f;
	if ( ( k & 7 ) == 0 ) v = 0;
	if ( ( k & 7 ) == 1 ) v = 1;
	if ( ( k & 7 ) == 2 ) v = 0.5f;
	if ( signedRange && ( k & 8 ) ) v = -v;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

#include "quad_c.inc"

static void tail( int n, int m ) {
	int v, j;
	int at = tess.numVertexes;
	for ( j = 0; j <= m; j++ ) printf( " %04x", tess.indexes[tess.numIndexes + j] );
	for ( v = at; v <= at + n; v++ ) {
		for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.normal[v][j] );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.tangent[v][j] );
		for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.texCoords[v][j] ) );
		for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.lightCoords[v][j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %04x", tess.color[v][j] );
		for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.lightdir[v][j] );
	}
}

static void stale( int first, int n, int m ) {
	int v, j;
	tess.numVertexes = first;
	tess.numIndexes = next32() % 200;
	for ( j = 0; j <= m; j++ ) tess.indexes[tess.numIndexes + j] = (glIndex_t)next32();
	for ( v = first; v <= first + n; v++ ) {
		for ( j = 0; j < 4; j++ ) tess.xyz[v][j] = pick();
		for ( j = 0; j < 4; j++ ) tess.normal[v][j] = (int16_t)next32();
		for ( j = 0; j < 4; j++ ) tess.tangent[v][j] = (int16_t)next32();
		for ( j = 0; j < 2; j++ ) tess.texCoords[v][j] = pick();
		for ( j = 0; j < 2; j++ ) tess.lightCoords[v][j] = pick();
		for ( j = 0; j < 4; j++ ) tess.color[v][j] = (uint16_t)next32();
		for ( j = 0; j < 4; j++ ) tess.lightdir[v][j] = (int16_t)next32();
	}
}

static int check( int first, int n, int m, int startIndexes ) {
	if ( tess.numVertexes != first + n || tess.numIndexes != startIndexes + m ) {
		fprintf( stderr, "counters\n" );
		return 0;
	}
	tess.numVertexes = first;
	tess.numIndexes = startIndexes;
	return 1;
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static polyVert_t corners[64];
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int first, j, v, start;
		if ( ( k & 3 ) == 0 ) first = 65536 - 70 + next32() % 100; // near the index wrap
		else if ( ( k & 3 ) == 1 ) first = 0;
		else first = next32() % 4000;
		if ( k & 4 ) {
			vec3_t origin, left, up;
			float color[4], st[4];
			for ( j = 0; j < 3; j++ ) origin[j] = pick();
			for ( j = 0; j < 3; j++ ) left[j] = ( k & 8 ) ? unit( 1 ) * 40 : pick();
			for ( j = 0; j < 3; j++ ) up[j] = ( k & 8 ) ? unit( 1 ) * 40 : pick();
			for ( j = 0; j < 4; j++ ) color[j] = unit( 0 );
			for ( j = 0; j < 4; j++ ) st[j] = ( k & 16 ) ? pick() : unit( 0 );
			for ( j = 0; j < 3; j++ ) backEnd.viewParms.or.axis[0][j] = unit( 1 );
			stale( first, 4, 6 );
			printf( "s %d", first );
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( origin[j] ) );
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( left[j] ) );
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( up[j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %08x", bits( color[j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %08x", bits( st[j] ) );
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.axis[0][j] ) );
			printf( " :" );
			tail( 4, 6 );
			start = tess.numIndexes;
			RB_AddQuadStampExt( origin, left, up, color, st[0], st[1], st[2], st[3] );
			if ( !check( first, 4, 6, start ) ) return 2;
			printf( " =" );
			tail( 4, 6 );
		} else {
			srfPoly_t poly;
			int n = next32() % 64, m;
			if ( ( k & 0x30 ) == 0 ) n = next32() % 4; // none, one, two (no triangle) or three
			m = n > 2 ? 3 * ( n - 2 ) : 0;
			for ( v = 0; v < n; v++ ) {
				for ( j = 0; j < 3; j++ ) corners[v].xyz[j] = pick();
				for ( j = 0; j < 2; j++ ) corners[v].st[j] = pick();
				for ( j = 0; j < 4; j++ ) corners[v].modulate[j] = (byte)next32();
			}
			poly.numVerts = n;
			poly.verts = corners;
			stale( first, n, m );
			printf( "f %d %d", first, n );
			for ( v = 0; v < n; v++ ) {
				for ( j = 0; j < 3; j++ ) printf( " %08x", bits( corners[v].xyz[j] ) );
				for ( j = 0; j < 2; j++ ) printf( " %08x", bits( corners[v].st[j] ) );
				for ( j = 0; j < 4; j++ ) printf( " %02x", corners[v].modulate[j] );
			}
			printf( " :" );
			tail( n, m );
			start = tess.numIndexes;
			RB_SurfacePolychain( &poly );
			if ( !check( first, n, m, start ) ) return 2;
			printf( " =" );
			tail( n, m );
		}
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
