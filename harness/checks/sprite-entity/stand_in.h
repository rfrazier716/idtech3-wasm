// Stands in for tr_local.h (SDL and OpenGL headers) for RB_SurfaceSprite of
// renderergl2/tr_surface.c, which check.py pulls in by extract. Types and
// macros as in tr_local.h, tr_types.h and q_shared.h. RB_AddQuadStamp, whose
// batching the quad-batch check covers, only records the quad it is given.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif
typedef unsigned char byte;
typedef float vec_t;
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef int qboolean;
static vec3_t vec3_origin = { 0, 0, 0 };
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
#define VectorMA( v, s, b, o ) ( ( o )[0] = ( v )[0] + ( b )[0] * ( s ), ( o )[1] = ( v )[1] + ( b )[1] * ( s ), ( o )[2] = ( v )[2] + ( b )[2] * ( s ) )
#define VectorScale4( a, b, c ) ( ( c )[0] = ( a )[0] * ( b ), ( c )[1] = ( a )[1] * ( b ), ( c )[2] = ( a )[2] * ( b ), ( c )[3] = ( a )[3] * ( b ) )
typedef struct {
	vec3_t origin;
	float radius;
	float rotation;
	byte shaderRGBA[4];
} refEntity_t;
typedef struct { refEntity_t e; } trRefEntity_t;
typedef struct { vec3_t axis[3]; } orientation_t;
typedef struct { orientation_t or; qboolean isMirror; } viewParms_t;
typedef struct { viewParms_t viewParms; trRefEntity_t *currentEntity; } backEndState_t;
extern backEndState_t backEnd;
void RB_AddQuadStamp( vec3_t origin, vec3_t left, vec3_t up, float color[4] );
