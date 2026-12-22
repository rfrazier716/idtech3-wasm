// Stands in for tr_local.h (SDL and OpenGL headers) for the waveform value
// functions of tr_shade_calc.c, which are pulled in by extract.
float R_NoiseGet4f( float x, float y, float z, double t );
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define FUNCTABLE_SIZE 1024
#define FUNCTABLE_MASK ( FUNCTABLE_SIZE - 1 )
#define ERR_DROP 1
typedef enum { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH, GF_NOISE } genFunc_t;
typedef struct { genFunc_t func; float base, amplitude, phase, frequency; } waveForm_t;
typedef struct { float matrix[2][2]; float translate[2]; } texModInfo_t;
typedef struct { char name[64]; } shader_t;
typedef struct { double shaderTime; shader_t *shader; } tess_t;
extern tess_t tess;
typedef struct { float identityLight; float sinTable[FUNCTABLE_SIZE], triangleTable[FUNCTABLE_SIZE], squareTable[FUNCTABLE_SIZE],
	sawToothTable[FUNCTABLE_SIZE], inverseSawToothTable[FUNCTABLE_SIZE]; } tr_t;
extern tr_t tr;
typedef struct { void ( *Error )( int, const char *, ... ); } ri_t;
extern ri_t ri;
