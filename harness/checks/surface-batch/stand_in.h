// Stands in for tr_local.h (SDL and OpenGL headers) for
// RB_SurfaceVertsAndIndexes of renderergl2/tr_surface.c, which check.py pulls
// in by extract. Types and macros as in tr_local.h, q_shared.h and
// tr_extramath.h; the batch is large enough to reach the 16-bit index wrap.
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define SHADER_MAX_VERTEXES 66000
#define SHADER_MAX_INDEXES 1024
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorCopy2( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1] )
#define VectorCopy4( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2], ( b )[3] = ( a )[3] )
enum {
	ATTR_POSITION = 1 << 0, ATTR_TEXCOORD = 1 << 1, ATTR_LIGHTCOORD = 1 << 2, ATTR_TANGENT = 1 << 3,
	ATTR_NORMAL = 1 << 4, ATTR_COLOR = 1 << 5, ATTR_PAINTCOLOR = 1 << 6, ATTR_LIGHTDIRECTION = 1 << 7,
};
typedef struct {
	vec3_t xyz;
	vec2_t st;
	vec2_t lightmap;
	int16_t normal[4];
	int16_t tangent[4];
	int16_t lightdir[4];
	uint16_t color[4];
} srfVert_t;
typedef struct { int vertexAttribs; } shader_t;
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
	shader_t *shader;
	vao_t *vao;
	int dlightBits, pshadowBits;
	int numIndexes, numVertexes;
} tess_t;
extern tess_t tess;
// The VAO switch and the overflow flush stay in C around the Rust call.
#define RB_CheckVao( vao ) ( (void)( vao ) )
#define RB_CHECKOVERFLOW( v, i ) ( (void)0 )
