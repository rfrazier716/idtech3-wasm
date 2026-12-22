// Stands in for tr_local.h (SDL and OpenGL headers) for the vertex deform
// functions of tr_shade_calc.c, which check.py pulls in by extract.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define FUNCTABLE_SIZE 1024
#define FUNCTABLE_MASK ( FUNCTABLE_SIZE - 1 )
#define ERR_DROP 1
#define SHADER_MAX_VERTEXES 64
#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif
typedef float vec3_t[3];
typedef enum { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH, GF_NOISE } genFunc_t;
typedef struct { genFunc_t func; float base, amplitude, phase, frequency; } waveForm_t;
typedef struct {
	int deformation;
	vec3_t moveVector;
	waveForm_t deformationWave;
	float deformationSpread;
	float bulgeWidth, bulgeHeight, bulgeSpeed;
} deformStage_t;
typedef struct { char name[64]; } shader_t;
typedef struct {
	float xyz[SHADER_MAX_VERTEXES][4];
	int16_t normal[SHADER_MAX_VERTEXES][4];
	float texCoords[SHADER_MAX_VERTEXES][2];
	int numVertexes;
	double shaderTime;
	shader_t *shader;
} tess_t;
extern tess_t tess;
typedef struct { float sinTable[FUNCTABLE_SIZE], triangleTable[FUNCTABLE_SIZE], squareTable[FUNCTABLE_SIZE],
	sawToothTable[FUNCTABLE_SIZE], inverseSawToothTable[FUNCTABLE_SIZE]; } tr_t;
extern tr_t tr;
typedef struct { struct { int time; } refdef; } backEnd_t;
extern backEnd_t backEnd;
typedef struct { void ( *Error )( int, const char *, ... ); } ri_t;
extern ri_t ri;
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
#define VectorAdd( a, b, c ) ( ( c )[0] = ( a )[0] + ( b )[0], ( c )[1] = ( a )[1] + ( b )[1], ( c )[2] = ( a )[2] + ( b )[2] )
static void R_VaoUnpackNormal( vec3_t v, int16_t *pack ) {
	v[0] = pack[0] / 32767.0f;
	v[1] = pack[1] / 32767.0f;
	v[2] = pack[2] / 32767.0f;
}
