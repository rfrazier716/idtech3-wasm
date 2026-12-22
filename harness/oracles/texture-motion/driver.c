// Runs the real tcMod functions of tr_shade_calc.c (extracted by check.py into
// motion_c.inc) on a seeded stream and prints inputs and answers as bit patterns.
#include "stand_in.h"
#include <string.h>

tess_t tess;
tr_t tr;
static void oracle_error( int code, const char *fmt, ... ) { exit( 3 ); }
ri_t ri = { oracle_error };

#include "motion_c.inc"

static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static uint64_t bits64( double f ) { uint64_t u; memcpy( &u, &f, 8 ); return u; }
static float pick( int scale ) {
	// Mixed magnitudes and signs, some whole numbers, some zero.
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
	int queries = argc > 2 ? atoi( argv[2] ) : 100000;
	int i;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	// The tables as tr_init.c's R_InitFunctionTables makes them.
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
		int kind = ( k >> 4 ) % 5;
		double t = ( (int)( next32() % 4000001 ) - 1000000 ) * 0.00137;
		float m[6], p[6];
		int j, func = 1 + ( k >> 12 ) % 5;
		static const int funcs[] = { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH };
		waveForm_t wf;
		texModInfo_t tmi;
		for ( j = 0; j < 6; j++ ) p[j] = pick( scale );
		if ( !( k & 3 ) ) t = floor( t );
		tess.shaderTime = t;
		memset( m, 0, sizeof m );
		switch ( kind ) {
		case 0: RB_CalcScrollTexMatrix( p, m ); break;
		case 1: RB_CalcScaleTexMatrix( p, m ); break;
		case 2:
			wf.func = funcs[func]; wf.base = p[0]; wf.amplitude = p[1]; wf.phase = p[2]; wf.frequency = p[3];
			if ( !( k & 0x10000 ) ) wf.base += 2.0f; // keep the divisor away from zero most of the time
			p[0] = wf.base;
			RB_CalcStretchTexMatrix( &wf, m );
			break;
		case 3:
			tmi.matrix[0][0] = p[0]; tmi.matrix[0][1] = p[1]; tmi.matrix[1][0] = p[2]; tmi.matrix[1][1] = p[3];
			tmi.translate[0] = p[4]; tmi.translate[1] = p[5];
			RB_CalcTransformTexMatrix( &tmi, m );
			break;
		default: RB_CalcRotateTexMatrix( p[0] * 20, m ); p[0] *= 20; break;
		}
		printf( "q %d %d %016llx", kind, kind == 2 ? func : 0, (unsigned long long)bits64( t ) );
		for ( j = 0; j < 6; j++ ) printf( " %08x", bits( p[j] ) );
		for ( j = 0; j < 6; j++ ) printf( " %08x", bits( m[j] ) );
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
