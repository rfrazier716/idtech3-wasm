/* The parts of renderergl2/tr_local.h that tr_curve.c uses, for the patch-grid check. */
#include "qcommon/q_shared.h"
#include <stdlib.h>

#define MAX_PATCH_SIZE 32
#define MAX_GRID_SIZE 65
#define PATCH_STITCHING
typedef unsigned short glIndex_t;
typedef enum { SF_BAD, SF_GRID = 4 } surfaceType_t;

typedef struct {
	vec3_t xyz; vec2_t st; vec2_t lightmap;
	int16_t normal[4]; int16_t tangent[4]; int16_t lightdir[4]; uint16_t color[4];
} srfVert_t;
#define srfVert_t_cleared(x) srfVert_t (x) = {{0, 0, 0}, {0, 0}, {0, 0}, {0, 0, 0, 0}, {0, 0, 0, 0}, {0, 0, 0, 0}, {0, 0, 0, 0}}

typedef struct srfBspSurface_s {
	surfaceType_t surfaceType;
	int dlightBits, pshadowBits;
	vec3_t cullBounds[2]; vec3_t cullOrigin; float cullRadius; cplane_t cullPlane;
	int numIndexes; glIndex_t *indexes;
	int numVerts; srfVert_t *verts;
	vec3_t lodOrigin; float lodRadius; int lodFixed, lodStitched;
	int width, height; float *widthLodError, *heightLodError;
} srfBspSurface_t;

typedef struct { void *(*Malloc)( int ); void (*Free)( void * ); void *(*Hunk_Alloc)( int, int ); } refimport_t;
extern refimport_t ri;
extern cvar_t *r_subdivisions;
void R_VaoPackNormal( int16_t *out, vec3_t v );
qboolean R_CalcTangentVectors( srfVert_t *dv[3] );
#define VectorCopy4(a,b) ((b)[0]=(a)[0],(b)[1]=(a)[1],(b)[2]=(a)[2],(b)[3]=(a)[3])
