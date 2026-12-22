// Stands in for tr_local.h (SDL and OpenGL headers) for the beam surfaces of
// renderergl2/tr_surface.c (DoRailCore, DoRailDiscs, RB_SurfaceRailRings,
// RB_SurfaceRailCore, RB_SurfaceLightningBolt) and the q_math.c helpers they
// call, which check.py pulls in by extract. Types and macros as in
// tr_local.h, tr_types.h and q_shared.h; the batch is large enough to reach
// the 16-bit index wrap.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define assert( x ) ( (void)0 )
#define SHADER_MAX_VERTEXES 70000
#define SHADER_MAX_INDEXES 4000
#ifndef M_PI
#define M_PI 3.14159265358979323846
#endif
#define DEG2RAD( a ) ( ( (a) * M_PI ) / 180.0F )
typedef unsigned char byte;
typedef float vec_t;
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
#define Q_fabs fabsf
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorAdd( a, b, c ) ( ( c )[0] = ( a )[0] + ( b )[0], ( c )[1] = ( a )[1] + ( b )[1], ( c )[2] = ( a )[2] + ( b )[2] )
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
#define VectorMA( v, s, b, o ) ( ( o )[0] = ( v )[0] + ( b )[0] * ( s ), ( o )[1] = ( v )[1] + ( b )[1] * ( s ), ( o )[2] = ( v )[2] + ( b )[2] * ( s ) )
static void CrossProduct( const vec3_t v1, const vec3_t v2, vec3_t cross ) {
	cross[0] = v1[1] * v2[2] - v1[2] * v2[1];
	cross[1] = v1[2] * v2[0] - v1[0] * v2[2];
	cross[2] = v1[0] * v2[1] - v1[1] * v2[0];
}
typedef struct { int integer; float value; } cvar_t;
extern cvar_t *r_railWidth, *r_railCoreWidth, *r_railSegmentLength;
typedef struct {
	vec3_t origin, oldorigin;
	byte shaderRGBA[4];
} refEntity_t;
typedef struct { refEntity_t e; } trRefEntity_t;
typedef struct vao_s vao_t;
typedef struct {
	glIndex_t indexes[SHADER_MAX_INDEXES];
	vec4_t xyz[SHADER_MAX_VERTEXES];
	vec2_t texCoords[SHADER_MAX_VERTEXES];
	uint16_t color[SHADER_MAX_VERTEXES][4];
	vao_t *vao;
	int numIndexes, numVertexes;
} tess_t;
extern tess_t tess;
typedef struct { vec3_t origin; } orientation_t;
typedef struct { orientation_t or; } viewParms_t;
typedef struct { viewParms_t viewParms; trRefEntity_t *currentEntity; } backEndState_t;
extern backEndState_t backEnd;
// The VAO switch and the overflow flush stay in C around the Rust call.
#define RB_CheckVao( vao ) ( (void)( vao ) )
#define RB_CHECKOVERFLOW( v, i ) ( (void)0 )
void ProjectPointOnPlane( vec3_t dst, const vec3_t p, const vec3_t normal );
void PerpendicularVector( vec3_t dst, const vec3_t src );
void MatrixMultiply( float in1[3][3], float in2[3][3], float out[3][3] );
