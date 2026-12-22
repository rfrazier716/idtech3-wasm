// Runs the real RB_AddQuadStampExt and RB_SurfacePolychain of tr_surface.c
// (with R_VaoPackNormal and R_VaoPackColor of tr_vbo.c; extracted by check.py
// into mesh_c.inc) on seeded quads and polygons appended to a batch full of
// stale values, and prints, as bit patterns: the input, the batch tail before
// (one slot past the new geometry in every column) and after.
#include "stand_in.h"

tess_t tess;
backEndState_t backEnd;
static trRefEntity_t entity;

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

#include "mesh_c.inc"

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
	static mdvVertex_t verts[2 * 80];
	static mdvSt_t st[80];
	static glIndex_t indexes[240];
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	backEnd.currentEntity = &entity;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int first, j, v, start, n, m, f;
		mdvSurface_t surf;
		if ( ( k & 3 ) == 0 ) first = 65536 - 70 + next32() % 100;
		else if ( ( k & 3 ) == 1 ) first = 0;
		else first = next32() % 4000;
		n = next32() % 81;
		m = ( next32() % 81 ) * 3 % 241;
		if ( ( k & 0x30 ) == 0 ) n = next32() % 3;
		for ( v = 0; v < 2 * n; v++ ) {
			for ( j = 0; j < 3; j++ ) verts[v].xyz[j] = pick();
			for ( j = 0; j < 4; j++ ) verts[v].normal[j] = ( k & 64 ) ? (int16_t)next32() : (int16_t)( (int)( next32() % 65535 ) - 32767 );
			for ( j = 0; j < 4; j++ ) verts[v].tangent[j] = (int16_t)next32();
		}
		for ( v = 0; v < n; v++ ) for ( j = 0; j < 2; j++ ) st[v].st[j] = pick();
		for ( j = 0; j < m; j++ ) indexes[j] = (glIndex_t)( ( k & 128 ) ? next32() : next32() % ( n + 1 ) );
		surf.numVerts = n; surf.verts = verts; surf.st = st;
		surf.numIndexes = m; surf.indexes = indexes;
		entity.e.frame = next32() & 1;
		entity.e.oldframe = ( k & 256 ) ? entity.e.frame : 1 - entity.e.frame;
		entity.e.backlerp = ( k & 512 ) ? 0.0f : ( k & 1024 ) ? 1.0f : unit( 0 );
		stale( first, n, m );
		printf( "m %d %d %d %d %08x", first, n, m, entity.e.frame != entity.e.oldframe && entity.e.backlerp != 0, bits( entity.e.backlerp ) );
		for ( f = 0; f < 2; f++ ) {
			int fr = f ? entity.e.oldframe : entity.e.frame;
			for ( v = 0; v < n; v++ ) {
				mdvVertex_t *p = &verts[fr * n + v];
				for ( j = 0; j < 3; j++ ) printf( " %08x", bits( p->xyz[j] ) );
				for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)p->normal[j] );
				for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)p->tangent[j] );
			}
		}
		for ( v = 0; v < n; v++ ) for ( j = 0; j < 2; j++ ) printf( " %08x", bits( st[v].st[j] ) );
		for ( j = 0; j < m; j++ ) printf( " %04x", indexes[j] );
		printf( " :" );
		tail( n, m );
		start = tess.numIndexes;
		RB_SurfaceMesh( &surf );
		if ( !check( first, n, m, start ) ) return 2;
		printf( " =" );
		tail( n, m );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
