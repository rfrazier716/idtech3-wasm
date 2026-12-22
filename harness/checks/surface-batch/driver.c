// Runs the real RB_SurfaceVertsAndIndexes of tr_surface.c (extracted by
// check.py into batch_c.inc) on seeded surfaces appended to a batch full of
// stale values, and prints, as bit patterns: the surface, the batch tail
// before (one slot past the surface in every column) and after.
#include "stand_in.h"

tess_t tess;
static shader_t shader;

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
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

#include "batch_c.inc"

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

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static srfVert_t verts[40];
	static glIndex_t indexes[120];
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	tess.shader = &shader;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int n = next32() % 40, m = next32() % 120, v, j;
		int first;
		if ( ( k & 3 ) == 0 ) first = 65536 - 50 + next32() % 100; // near the index wrap
		else if ( ( k & 3 ) == 1 ) first = 0;
		else first = next32() % 4000;
		if ( ( k & 0x30 ) == 0 ) n = 0;
		if ( ( k & 0xc0 ) == 0 ) m = 0;
		// Every combination of the attribute bits, plus bits the copy ignores.
		shader.vertexAttribs = next32() & 0x7ff;
		if ( ( k & 0x700 ) == 0 ) shader.vertexAttribs = 0xbf;
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 3; j++ ) verts[v].xyz[j] = pick();
			for ( j = 0; j < 2; j++ ) verts[v].st[j] = pick();
			for ( j = 0; j < 2; j++ ) verts[v].lightmap[j] = pick();
			for ( j = 0; j < 4; j++ ) verts[v].normal[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) verts[v].tangent[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) verts[v].lightdir[j] = (int16_t)next32();
			for ( j = 0; j < 4; j++ ) verts[v].color[j] = (uint16_t)next32();
		}
		for ( j = 0; j < m; j++ ) indexes[j] = ( k & 0x800 ) ? (glIndex_t)next32() : next32() % ( n + 1 );
		// Stale batch contents where the surface goes, and one slot past it.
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
		printf( "q %d %d %d %d", first, shader.vertexAttribs, n, m );
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 3; j++ ) printf( " %08x", bits( verts[v].xyz[j] ) );
			for ( j = 0; j < 2; j++ ) printf( " %08x", bits( verts[v].st[j] ) );
			for ( j = 0; j < 2; j++ ) printf( " %08x", bits( verts[v].lightmap[j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)verts[v].normal[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)verts[v].tangent[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)verts[v].lightdir[j] );
			for ( j = 0; j < 4; j++ ) printf( " %04x", verts[v].color[j] );
		}
		for ( j = 0; j < m; j++ ) printf( " %04x", indexes[j] );
		printf( " :" );
		tail( n, m );
		{
			int startIndexes = tess.numIndexes;
			RB_SurfaceVertsAndIndexes( n, verts, m, indexes, 0, 0 );
			if ( tess.numVertexes != first + n || tess.numIndexes != startIndexes + m ) {
				fprintf( stderr, "counters\n" );
				return 2;
			}
			tess.numVertexes = first;
			tess.numIndexes = startIndexes;
		}
		printf( " =" );
		tail( n, m );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
