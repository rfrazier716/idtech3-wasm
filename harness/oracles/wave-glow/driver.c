// Runs the real waveform functions of tr_shade_calc.c (extracted by check.py into
// wave_c.inc) on a seeded stream and prints inputs and answers as bit patterns.
#include "stand_in.h"
#include <string.h>

tess_t tess;
tr_t tr;
static void oracle_error( int code, const char *fmt, ... ) { exit( 3 ); }
ri_t ri = { oracle_error };
float R_NoiseGet4f( float x, float y, float z, double t ) { return 0.25f; }

#include "wave_c.inc"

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
	int queries = argc > 2 ? atoi( argv[2] ) : 100000;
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
		double t = ( (int)( next32() % 4000001 ) - 1000000 ) * 0.00137;
		float p[6], out = 0;
		int j, func = 1 + ( k >> 12 ) % 5;
		static const int funcs[] = { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH };
		static const float lights[] = { 1.0f, 0.5f, 0.25f, 2.0f };
		waveForm_t wf;
		for ( j = 0; j < 6; j++ ) p[j] = pick( scale );
		if ( !( k & 3 ) ) t = floor( t );
		if ( !( k & 0x10000 ) ) p[0] = fabsf( p[0] ) * 0.1f; // most are in range, some not
		p[4] = lights[( k >> 20 ) & 3];
		tr.identityLight = p[4];
		tess.shaderTime = t;
		wf.func = funcs[func]; wf.base = p[0]; wf.amplitude = p[1]; wf.phase = p[2]; wf.frequency = p[3];
		switch ( kind ) {
		case 0: out = EvalWaveForm( &wf ); break;
		case 1: out = RB_CalcWaveAlphaSingle( &wf ); break;
		default: out = RB_CalcWaveColorSingle( &wf ); break;
		}
		printf( "q %d %d %016llx", kind, func, (unsigned long long)bits64( t ) );
		for ( j = 0; j < 6; j++ ) printf( " %08x", bits( p[j] ) );
		printf( " %08x\n", bits( out ) );
	}
	printf( "done\n" );
	return 0;
}
