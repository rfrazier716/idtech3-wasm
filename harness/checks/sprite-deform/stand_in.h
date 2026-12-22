// Stands in for tr_local.h (SDL and OpenGL headers) for the sprite deforms of
// tr_shade_calc.c, which check.py pulls in by extract.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#define SHADER_MAX_VERTEXES 1000
#define SHADER_MAX_INDEXES ( 6 * SHADER_MAX_VERTEXES )
#define PRINT_WARNING 2
typedef float vec_t;
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
typedef int qboolean;
typedef struct { char name[64]; } shader_t;
typedef struct {
	glIndex_t indexes[SHADER_MAX_INDEXES];
	vec4_t xyz[SHADER_MAX_VERTEXES];
	uint16_t color[SHADER_MAX_VERTEXES][4];
	int numVertexes, numIndexes, firstIndex;
	shader_t *shader;
} tess_t;
extern tess_t tess;
typedef struct { vec3_t axis[3]; qboolean nonNormalizedAxes; } refEntity_t;
typedef struct { refEntity_t e; } trRefEntity_t;
typedef struct { vec3_t origin; vec3_t axis[3]; } orientationr_t;
typedef struct { orientationr_t or; qboolean isMirror; } viewParms_t;
typedef struct { trRefEntity_t *currentEntity; viewParms_t viewParms; orientationr_t or; } backEnd_t;
extern backEnd_t backEnd;
typedef struct { trRefEntity_t worldEntity; } tr_t;
extern tr_t tr;
typedef struct { void ( *Printf )( int, const char *, ... ); } ri_t;
extern ri_t ri;
extern vec3_t vec3_origin;
void RB_AddQuadStamp( vec3_t origin, vec3_t left, vec3_t up, float color[4] );
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
#define VectorMA( v, s, b, o ) ( ( o )[0] = ( v )[0] + ( b )[0] * ( s ), ( o )[1] = ( v )[1] + ( b )[1] * ( s ), ( o )[2] = ( v )[2] + ( b )[2] * ( s ) )
#define VectorScale4( a, b, c ) ( ( c )[0] = ( a )[0] * ( b ), ( c )[1] = ( a )[1] * ( b ), ( c )[2] = ( a )[2] * ( b ), ( c )[3] = ( a )[3] * ( b ) )
// q_shared.h and q_math.c, as written there.
static vec_t VectorLength( const vec3_t v ) { return ( vec_t )sqrt( v[0] * v[0] + v[1] * v[1] + v[2] * v[2] ); }
static void CrossProduct( const vec3_t v1, const vec3_t v2, vec3_t cross ) {
	cross[0] = v1[1] * v2[2] - v1[2] * v2[1];
	cross[1] = v1[2] * v2[0] - v1[0] * v2[2];
	cross[2] = v1[0] * v2[1] - v1[1] * v2[0];
}
static vec_t VectorNormalize( vec3_t v ) {
	float length, ilength;
	length = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
	if ( length ) {
		ilength = 1 / ( float )sqrt( length );
		length *= ilength;
		v[0] *= ilength;
		v[1] *= ilength;
		v[2] *= ilength;
	}
	return length;
}
