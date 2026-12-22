// Stands in for tr_local.h for MakeSkyVec, FillCloudySkySide and FillCloudBox
// of renderergl2/tr_sky.c, which check.py pulls in by extract. Types, macros
// and limits as in q_shared.h, qfiles.h and tr_local.h.
#include <math.h>
#include <setjmp.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef float vec_t;
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef int qboolean;
typedef unsigned short glIndex_t;
#define qfalse 0
#define qtrue 1
#define ERR_DROP 1
#define SHADER_MAX_VERTEXES 1000
#define SHADER_MAX_INDEXES ( 6 * SHADER_MAX_VERTEXES )
#define VectorAdd( a, b, c ) ( ( c )[0] = ( a )[0] + ( b )[0], ( c )[1] = ( a )[1] + ( b )[1], ( c )[2] = ( a )[2] + ( b )[2] )
typedef struct { vec3_t origin; } orientationr_t;
typedef struct { orientationr_t or; float zFar; } viewParms_t;
typedef struct { viewParms_t viewParms; } backEndState_t;
extern backEndState_t backEnd;
typedef struct {
	glIndex_t indexes[SHADER_MAX_INDEXES];
	vec4_t xyz[SHADER_MAX_VERTEXES];
	vec2_t texCoords[SHADER_MAX_VERTEXES];
	int numVertexes, numIndexes;
} shaderCommands_t;
extern shaderCommands_t tess;
typedef struct shader_s shader_t;
struct ri_s { void ( *Error )( int level, const char *fmt, ... ); long ( *ftol )( float f ); };
extern struct ri_s ri;
