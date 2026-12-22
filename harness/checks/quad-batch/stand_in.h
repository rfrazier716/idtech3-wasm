// Stands in for tr_local.h (SDL and OpenGL headers) for RB_AddQuadStampExt and
// RB_SurfacePolychain of renderergl2/tr_surface.c and the packers of
// tr_vbo.c, which check.py pulls in by extract. Types and macros as in
// tr_local.h, tr_types.h, q_shared.h and tr_extramath.h; the batch is large
// enough to reach the 16-bit index wrap.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define SHADER_MAX_VERTEXES 66000
#define SHADER_MAX_INDEXES 1024
typedef unsigned char byte;
typedef float vec_t;
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
static vec3_t vec3_origin = { 0, 0, 0 };
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorCopy4( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2], ( b )[3] = ( a )[3] )
#define VectorSet2( v, x, y ) ( ( v )[0] = ( x ), ( v )[1] = ( y ) )
typedef struct {
	vec3_t xyz;
	float st[2];
	byte modulate[4];
} polyVert_t;
typedef struct {
	int surfaceType;
	int hShader;
	int fogIndex;
	int numVerts;
	polyVert_t *verts;
} srfPoly_t;
typedef struct vao_s vao_t;
typedef struct {
	glIndex_t indexes[SHADER_MAX_INDEXES];
	vec4_t xyz[SHADER_MAX_VERTEXES];
	int16_t normal[SHADER_MAX_VERTEXES][4];
	int16_t tangent[SHADER_MAX_VERTEXES][4];
	vec2_t texCoords[SHADER_MAX_VERTEXES];
	vec2_t lightCoords[SHADER_MAX_VERTEXES];
	uint16_t color[SHADER_MAX_VERTEXES][4];
	int16_t lightdir[SHADER_MAX_VERTEXES][4];
	vao_t *vao;
	int numIndexes, numVertexes;
} tess_t;
extern tess_t tess;
typedef struct { vec3_t axis[3]; } orientation_t;
typedef struct { orientation_t or; } viewParms_t;
typedef struct { viewParms_t viewParms; } backEndState_t;
extern backEndState_t backEnd;
// The VAO switch and the overflow flush stay in C around the Rust call.
#define RB_CheckVao( vao ) ( (void)( vao ) )
#define RB_CHECKOVERFLOW( v, i ) ( (void)0 )
