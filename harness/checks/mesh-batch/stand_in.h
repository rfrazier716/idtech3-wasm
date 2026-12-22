// Stands in for tr_local.h (SDL and OpenGL headers) for RB_SurfaceMesh and
// LerpMeshVertexes of renderergl2/tr_surface.c and VectorLerp of
// tr_extramath.c, which check.py pulls in by extract. Types and macros as in
// tr_local.h, tr_types.h and q_shared.h; the batch is large enough to reach
// the 16-bit index wrap.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define SHADER_MAX_VERTEXES 66000
#define SHADER_MAX_INDEXES 1024
typedef float vec_t;
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorCopy4( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2], ( b )[3] = ( a )[3] )
typedef struct { vec3_t xyz; int16_t normal[4]; int16_t tangent[4]; } mdvVertex_t;
typedef struct { float st[2]; } mdvSt_t;
typedef struct {
	int numVerts;
	mdvVertex_t *verts;
	mdvSt_t *st;
	int numIndexes;
	glIndex_t *indexes;
} mdvSurface_t;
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
typedef struct { int frame, oldframe; float backlerp; } refEntity_t;
typedef struct { refEntity_t e; } trRefEntity_t;
typedef struct { trRefEntity_t *currentEntity; } backEndState_t;
extern backEndState_t backEnd;
// The VAO switch and the overflow flush stay in C around the Rust call.
#define RB_CheckVao( vao ) ( (void)( vao ) )
#define RB_CHECKOVERFLOW( v, i ) ( (void)0 )
