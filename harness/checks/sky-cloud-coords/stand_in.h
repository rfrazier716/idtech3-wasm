// Stands in for tr_local.h for MakeSkyVec and R_InitSkyTexCoords of renderergl2/tr_sky.c,
// which check.py pulls in by extract. Types and macros as in q_shared.h.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef float vec_t;
typedef float vec3_t[3];
typedef int qboolean;
#define qfalse 0
#define qtrue 1
#define SIDE_FRONT 0
#define SIDE_BACK 1
#define SIDE_ON 2
#define ERR_DROP 1
static vec3_t vec3_origin = { 0, 0, 0 };
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorAdd( a, b, c ) ( ( c )[0] = ( a )[0] + ( b )[0], ( c )[1] = ( a )[1] + ( b )[1], ( c )[2] = ( a )[2] + ( b )[2] )
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
typedef struct { float zFar; } viewParms_t;
typedef struct { viewParms_t viewParms; } backEndState_t;
extern backEndState_t backEnd;
struct ri_s { void ( *Error )( int level, const char *fmt, ... ); };
extern struct ri_s ri;
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
float Q_acos( float c );
vec_t VectorNormalize( vec3_t v );
