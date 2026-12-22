// Runs the real beam surfaces of tr_surface.c (RB_SurfaceRailCore,
// RB_SurfaceLightningBolt, RB_SurfaceRailRings, with DoRailCore, DoRailDiscs
// and the q_math.c helpers; extracted by check.py into beam_c.inc) on seeded
// beams appended to a batch full of stale values, and prints, as bit
// patterns: the input, the batch tail before (one slot past the new geometry)
// and after.
#include "stand_in.h"

tess_t tess;
backEndState_t backEnd;
static cvar_t railWidth, railCoreWidth, railSegmentLength;
cvar_t *r_railWidth = &railWidth, *r_railCoreWidth = &railCoreWidth, *r_railSegmentLength = &railSegmentLength;

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float range ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * ( range / 1000000.0f );
	if ( ( k & 15 ) == 0 ) v = 0;
	if ( ( k & 15 ) == 1 ) v = -0.0f;
	if ( ( k & 15 ) == 2 ) v = (int)v; // whole units
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }

#include "beam_c.inc"

static void tail( int n, int m ) {
	int v, j;
	for ( j = 0; j <= m; j++ ) printf( " %04x", tess.indexes[tess.numIndexes + j] );
	for ( v = tess.numVertexes; v <= tess.numVertexes + n; v++ ) {
		for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.texCoords[v][j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %04x", tess.color[v][j] );
	}
}

static void stale( int n, int m ) {
	int v, j;
	for ( j = 0; j <= m; j++ ) tess.indexes[tess.numIndexes + j] = (glIndex_t)next32();
	for ( v = tess.numVertexes; v <= tess.numVertexes + n; v++ ) {
		for ( j = 0; j < 4; j++ ) tess.xyz[v][j] = pick( 1000 );
		for ( j = 0; j < 2; j++ ) tess.texCoords[v][j] = pick( 10 );
		for ( j = 0; j < 4; j++ ) tess.color[v][j] = (uint16_t)next32();
	}
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static trRefEntity_t ent;
	int q;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	backEnd.currentEntity = &ent;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int first, j, kind = k % 3, n, m, startV, startI;
		float reach = ( k & 0x10 ) ? 40 : 3000;
		if ( ( k & 0x60 ) == 0 ) first = 65536 - 120 + next32() % 200; // near the index wrap
		else if ( ( k & 0x60 ) == 0x20 ) first = 0;
		else first = next32() % 4000;
		for ( j = 0; j < 3; j++ ) ent.e.oldorigin[j] = pick( 2000 );
		for ( j = 0; j < 3; j++ ) ent.e.origin[j] = ( k & 0x80 ) ? ent.e.oldorigin[j] + pick( reach ) : pick( 2000 );
		if ( ( k & 0x700 ) == 0 ) VectorCopy( ent.e.oldorigin, ent.e.origin ); // no length
		if ( ( k & 0x700 ) == 0x100 ) { // along an axis
			VectorCopy( ent.e.oldorigin, ent.e.origin );
			ent.e.origin[next32() % 3] += pick( reach );
		}
		for ( j = 0; j < 4; j++ ) ent.e.shaderRGBA[j] = (byte)next32();
		for ( j = 0; j < 3; j++ ) backEnd.viewParms.or.origin[j] = pick( 2000 );
		railWidth.integer = next32() % 64 - 4;
		railCoreWidth.integer = next32() % 16 - 2;
		railSegmentLength.value = 1 + ( next32() % 640 ) * 0.25f;
		if ( kind == 2 ) {
			// discs: as many as the C draws, found by a dry count
			int len;
			vec3_t vec;
			VectorSubtract( ent.e.origin, ent.e.oldorigin, vec );
			len = VectorNormalize( vec );
			n = len / railSegmentLength.value;
			if ( n <= 0 ) n = 1;
			if ( n > 1 ) n--;
			if ( n > 600 ) { q--; continue; }
			n *= 4;
		} else {
			n = kind == 0 ? 4 : 16;
		}
		m = n / 4 * 6;
		tess.numVertexes = startV = first;
		tess.numIndexes = startI = next32() % 200;
		stale( n, m );
		printf( "%c %d %d %d %d %08x", "clr"[kind], first, railWidth.integer, railCoreWidth.integer, n / 4,
			bits( railSegmentLength.value ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( ent.e.oldorigin[j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( ent.e.origin[j] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( backEnd.viewParms.or.origin[j] ) );
		for ( j = 0; j < 4; j++ ) printf( " %02x", ent.e.shaderRGBA[j] );
		printf( " :" );
		tail( n, m );
		if ( kind == 0 ) RB_SurfaceRailCore();
		else if ( kind == 1 ) RB_SurfaceLightningBolt();
		else RB_SurfaceRailRings();
		if ( tess.numVertexes != startV + n || tess.numIndexes != startI + m ) {
			fprintf( stderr, "counters\n" );
			return 2;
		}
		tess.numVertexes = startV;
		tess.numIndexes = startI;
		printf( " =" );
		tail( n, m );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
