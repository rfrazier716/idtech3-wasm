// Runs the real AutospriteDeform and Autosprite2Deform of tr_shade_calc.c
// (extracted by check.py into sprite_c.inc) on a seeded stream of batches and
// prints inputs and answers as bit patterns.
#include "stand_in.h"
#include <string.h>

tess_t tess;
tr_t tr;
backEnd_t backEnd;
vec3_t vec3_origin = { 0, 0, 0 };
static trRefEntity_t entity;
static void check_printf( int level, const char *fmt, ... ) { }
ri_t ri = { check_printf };
static shader_t shader = { "sprite" };

static float stamps[SHADER_MAX_VERTEXES / 4][9];
static int numStamps;
void RB_AddQuadStamp( vec3_t origin, vec3_t left, vec3_t up, float color[4] ) {
	memcpy( stamps[numStamps], origin, 12 );
	memcpy( stamps[numStamps] + 3, left, 12 );
	memcpy( stamps[numStamps] + 6, up, 12 );
	numStamps++;
	tess.numVertexes += 4;
	tess.numIndexes += 6;
}

#include "sprite_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 20001 ) - 10000 ) * 0.00137f * scale;
	if ( ( k & 7 ) == 0 ) v = floorf( v );
	if ( ( k & 31 ) == 1 ) v = 0;
	if ( ( k & 63 ) == 2 ) v = -0.0f;
	return v;
}
static void direction( float *v ) {
	int j;
	for ( j = 0; j < 3; j++ ) v[j] = pick( 1 );
	if ( next32() & 1 ) VectorNormalize( v );
}
static void quad( int at ) {
	uint32_t k = next32();
	vec3_t c, u, w;
	int j, r = next32() % 4;
	for ( j = 0; j < 3; j++ ) { c[j] = pick( 300 ); u[j] = pick( 20 ); w[j] = pick( 20 ); }
	if ( ( k & 3 ) == 0 ) VectorScale( w, 0.05f, w ); // a long thin beam
	for ( j = 0; j < 4; j++ ) {
		int corner = ( j + r ) & 3;
		float su = corner == 0 || corner == 3 ? 1 : -1, sw = corner < 2 ? 1 : -1;
		float *x = tess.xyz[at + j];
		switch ( ( k >> 2 ) % 8 ) {
		case 0: x[0] = pick( 50 ); x[1] = pick( 50 ); x[2] = pick( 50 ); break; // any four points
		case 1: VectorCopy( c, x ); break; // all in one point
		case 2: x[0] = floorf( c[0] ) + ( j & 1 ); x[1] = floorf( c[1] ) + ( j >> 1 ); x[2] = floorf( c[2] ); break; // a square
		default: VectorMA( c, su, u, x ); VectorMA( x, sw, w, x ); break; // a parallelogram
		}
		x[3] = pick( 1 );
		tess.color[at + j][0] = next32();
	}
}
static void corners( int q ) {
	static const int orders[4][6] = { { 0, 1, 3, 3, 1, 2 }, { 0, 1, 2, 0, 2, 3 }, { 3, 2, 1, 1, 0, 3 }, { 0, 3, 1, 1, 3, 2 } };
	uint32_t k = next32();
	int j;
	for ( j = 0; j < 6; j++ ) {
		if ( ( k & 7 ) == 7 ) tess.indexes[6 * q + j] = next32() % ( 4 * q + 8 );
		else tess.indexes[6 * q + j] = 4 * q + orders[k % 4][( j + 3 * ( ( k >> 4 ) & 1 ) ) % 6];
	}
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	int i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	tess.shader = &shader;
	for ( i = 0; i < queries; i++ ) {
		uint32_t k = next32();
		int kind = k & 1, world = ( k >> 1 ) & 1, mirror = ( k >> 2 ) & 1, stretch = ( k >> 3 ) & 1;
		int n = next32() % 41, m, j, v;
		if ( ( k >> 4 ) & 3 ) n &= ~3;
		m = ( n + 3 ) & ~3;
		for ( j = 0; j < 3; j++ ) { direction( backEnd.viewParms.or.axis[j] ); direction( backEnd.or.axis[j] ); }
		direction( entity.e.axis[0] );
		if ( ( ( k >> 6 ) & 7 ) == 0 ) VectorScale( entity.e.axis[0], 0, entity.e.axis[0] );
		if ( ( ( k >> 6 ) & 7 ) == 1 ) VectorScale( entity.e.axis[0], 3.5f, entity.e.axis[0] );
		entity.e.nonNormalizedAxes = stretch;
		tr.worldEntity.e.nonNormalizedAxes = 0;
		backEnd.currentEntity = world ? &tr.worldEntity : &entity;
		backEnd.viewParms.isMirror = mirror;
		for ( v = 0; v < m; v += 4 ) { quad( v ); corners( v / 4 ); }
		tess.numVertexes = n;
		tess.numIndexes = ( n >> 2 ) * 6;
		printf( "q %d %d %d %d %d", kind, world, mirror, stretch, m );
		for ( j = 0; j < 9; j++ ) printf( " %08x", bits( backEnd.viewParms.or.axis[j / 3][j % 3] ) );
		for ( j = 0; j < 9; j++ ) printf( " %08x", bits( backEnd.or.axis[j / 3][j % 3] ) );
		for ( j = 0; j < 3; j++ ) printf( " %08x", bits( entity.e.axis[0][j] ) );
		for ( v = 0; v < m; v++ ) for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		for ( j = 0; j < m / 4 * 6; j++ ) printf( " %04x", tess.indexes[j] );
		printf( " =" );
		if ( kind == 0 ) {
			numStamps = 0;
			AutospriteDeform();
			for ( v = 0; v < numStamps; v++ ) for ( j = 0; j < 9; j++ ) printf( " %08x", bits( stamps[v][j] ) );
		} else {
			Autosprite2Deform();
			for ( v = 0; v < m; v++ ) for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		}
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
