// Stands in for tr_local.h (SDL and OpenGL headers) for LodErrorForVolume and
// RB_SurfaceGrid of renderergl2/tr_surface.c, which check.py pulls in by
// extract. Types and macros as in tr_local.h and q_shared.h; the batch is
// large enough to reach the 16-bit index wrap and to hold the largest grid,
// so the flush between strips (which stays C) never runs here.
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define SHADER_MAX_VERTEXES 66000
#define SHADER_MAX_INDEXES 30000
#define MAX_GRID_SIZE 65
typedef enum { qfalse, qtrue } qboolean;
typedef float vec2_t[2];
typedef float vec3_t[3];
typedef float vec4_t[4];
typedef unsigned short glIndex_t;
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorCopy2( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1] )
#define VectorCopy4( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2], ( b )[3] = ( a )[3] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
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
typedef struct {
	int dlightBits, pshadowBits;
	vec3_t lodOrigin;
	float lodRadius;
	int width, height;
	float *widthLodError, *heightLodError;
	int numVerts;
	srfVert_t *verts;
	int numIndexes;
	glIndex_t *indexes;
} srfBspSurface_t;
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
	int fogNum, cubemapIndex;
	int dlightBits, pshadowBits;
	int numIndexes, numVertexes;
} tess_t;
extern tess_t tess;
typedef struct { vec3_t origin; vec3_t axis[3]; } orientationr_t;
typedef struct { orientationr_t or; } viewParms_t;
typedef struct { orientationr_t or; viewParms_t viewParms; } backEndState_t;
extern backEndState_t backEnd;
typedef struct { float value; } cvar_t;
extern cvar_t *r_lodCurveError;
// The VAO cache (off by default), the VAO switch and the flush stay in C
// around the Rust calls; a flush here is a mistake of the driver.
#define RB_SurfaceVaoCached( ... ) qfalse
#define RB_CheckVao( vao ) ( (void)( vao ) )
extern int flushes;
#define RB_EndSurface() ( flushes++ )
#define RB_BeginSurface( s, f, c ) ( (void)0 )
