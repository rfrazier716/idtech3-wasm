// Stands in for tr_local.h and q_shared.h (SDL and OpenGL headers) for
// RB_CalcDeformNormals of tr_shade_calc.c and the helpers it calls, which
// check.py pulls in by extract from the engine sources.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define SHADER_MAX_VERTEXES 64
#define ID_INLINE inline
typedef float vec_t;
typedef vec_t vec3_t[3];
typedef union { float f; int i; unsigned int ui; } floatint_t;
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
typedef enum { GF_NONE, GF_SIN, GF_SQUARE, GF_TRIANGLE, GF_SAWTOOTH, GF_INVERSE_SAWTOOTH, GF_NOISE } genFunc_t;
typedef struct { genFunc_t func; float base, amplitude, phase, frequency; } waveForm_t;
typedef struct { int deformation; waveForm_t deformationWave; } deformStage_t;
typedef struct {
	float xyz[SHADER_MAX_VERTEXES][4];
	int16_t normal[SHADER_MAX_VERTEXES][4];
	int numVertexes;
	double shaderTime;
} tess_t;
extern tess_t tess;
void R_NoiseInit( void );
float R_NoiseGet4f( float x, float y, float z, double t );
