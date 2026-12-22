// Runs the real RB_CalcDeformVertexes, RB_CalcBulgeVertexes and RB_CalcMoveVertexes
// of tr_shade_calc.c (extracted by check.py into deform_c.inc) on a seeded stream
// of vertex batches and prints inputs and answers as bit patterns.
#include "stand_in.h"
#include <string.h>

tess_t tess;
tr_t tr;
backEnd_t backEnd;
static void check_error( int code, const char *fmt, ... ) { exit( 3 ); }
ri_t ri = { check_error };

#include "deform_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static uint64_t bits64( double f ) { uint64_t u; memcpy( &u, &f, 8 ); return u; }
static float pick( int scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 20001 ) - 10000 ) * 0.00137f;
	if ( scale == 1 ) v *= 0.01f;
	if ( scale == 2 ) v *= 40.0f;
	if ( ( k & 7 ) == 0 ) v = floorf( v );
	if ( ( k & 31 ) == 1 ) v = 0;
	return v;
}
static void table( const char *name, float *t ) {
	int i;
	printf( "table %s", name );
	for ( i = 0; i < FUNCTABLE_SIZE; i++ ) printf( " %08x", bits( t[i] ) );
	printf( "\n" );
}

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	static const int funcs[] = { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH };
	int i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( i = 0; i < FUNCTABLE_SIZE; i++ ) {
		float f = (float)i / FUNCTABLE_SIZE;
		tr.sinTable[i] = sin( f * M_PI * 2 );
		tr.squareTable[i] = ( i < FUNCTABLE_SIZE / 2 ) ? 1.0f : -1.0f;
		tr.sawToothTable[i] = f;
		tr.inverseSawToothTable[i] = 1.0f - tr.sawToothTable[i];
		if ( i < FUNCTABLE_SIZE / 2 ) {
			tr.triangleTable[i] = i < FUNCTABLE_SIZE / 4 ? 4.0f * i / FUNCTABLE_SIZE
				: 1.0f - 4.0f * ( i - FUNCTABLE_SIZE / 4 ) / FUNCTABLE_SIZE;
		} else {
			tr.triangleTable[i] = -tr.triangleTable[i - FUNCTABLE_SIZE / 2];
		}
	}
	table( "sin", tr.sinTable ); table( "square", tr.squareTable ); table( "sawtooth", tr.sawToothTable );
	table( "inverse", tr.inverseSawToothTable ); table( "triangle", tr.triangleTable );
	for ( i = 0; i < queries; i++ ) {
		uint32_t k = next32();
		int scale = ( k >> 8 ) % 3;
		int kind = ( k >> 4 ) % 3;
		int func = 1 + ( k >> 12 ) % 5;
		int n = next32() % 12, j, v;
		double t = ( (int)( next32() % 4000001 ) - 1000000 ) * 0.00137;
		deformStage_t ds;
		float p[11];
		memset( &ds, 0, sizeof ds );
		for ( j = 0; j < 11; j++ ) p[j] = pick( scale );
		if ( !( k & 3 ) ) t = floor( t );
		if ( !( k & 0x10000 ) ) p[0] = fabsf( p[0] ) * 0.1f;
		if ( !( k & 0x20000 ) ) p[3] = 0; // frequency zero: the whole surface moves together
		ds.deformationWave.func = funcs[func];
		ds.deformationWave.base = p[0]; ds.deformationWave.amplitude = p[1];
		ds.deformationWave.phase = p[2]; ds.deformationWave.frequency = p[3];
		ds.deformationSpread = p[4];
		ds.bulgeWidth = p[5]; ds.bulgeHeight = p[6]; ds.bulgeSpeed = p[7];
		ds.moveVector[0] = p[8]; ds.moveVector[1] = p[9]; ds.moveVector[2] = p[10];
		tess.shaderTime = t;
		backEnd.refdef.time = (int)( next32() % 2000000 ) - 100000;
		tess.numVertexes = n;
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 4; j++ ) tess.xyz[v][j] = pick( 2 );
			for ( j = 0; j < 3; j++ ) tess.normal[v][j] = (int16_t)( next32() % 65536 );
			tess.normal[v][3] = 0;
			if ( ( k >> 24 ) & 1 ) { tess.normal[v][0] = 32767; tess.normal[v][1] = -32768; }
			for ( j = 0; j < 2; j++ ) tess.texCoords[v][j] = pick( 0 );
		}
		printf( "q %d %d %d %016llx %d", kind, func, n, (unsigned long long)bits64( t ), backEnd.refdef.time );
		for ( j = 0; j < 11; j++ ) printf( " %08x", bits( p[j] ) );
		for ( v = 0; v < n; v++ ) {
			for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
			for ( j = 0; j < 4; j++ ) printf( " %04x", (uint16_t)tess.normal[v][j] );
			for ( j = 0; j < 2; j++ ) printf( " %08x", bits( tess.texCoords[v][j] ) );
		}
		switch ( kind ) {
		case 0: RB_CalcDeformVertexes( &ds ); break;
		case 1: RB_CalcBulgeVertexes( &ds ); break;
		default: RB_CalcMoveVertexes( &ds ); break;
		}
		printf( " =" );
		for ( v = 0; v < n; v++ ) for ( j = 0; j < 4; j++ ) printf( " %08x", bits( tess.xyz[v][j] ) );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
