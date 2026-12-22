// Stands in for tr_local.h (SDL and OpenGL headers) for R_GetPortalOrientations
// of renderergl2/tr_main.c and the q_math.c functions it calls, which check.py
// pulls in by extract. Types and macros as in tr_local.h, tr_types.h and
// q_shared.h. R_PlaneForSurface and R_RotateForEntity, which other checks
// cover, only hand back what the driver put in place.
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
#define qfalse 0
#define qtrue 1
#define DEG2RAD( a ) ( ( ( a ) * M_PI ) / 180.0F )
static vec3_t vec3_origin = { 0, 0, 0 };
#define DotProduct( x, y ) ( ( x )[0] * ( y )[0] + ( x )[1] * ( y )[1] + ( x )[2] * ( y )[2] )
#define VectorSubtract( a, b, c ) ( ( c )[0] = ( a )[0] - ( b )[0], ( c )[1] = ( a )[1] - ( b )[1], ( c )[2] = ( a )[2] - ( b )[2] )
#define VectorCopy( a, b ) ( ( b )[0] = ( a )[0], ( b )[1] = ( a )[1], ( b )[2] = ( a )[2] )
#define VectorScale( v, s, o ) ( ( o )[0] = ( v )[0] * ( s ), ( o )[1] = ( v )[1] * ( s ), ( o )[2] = ( v )[2] * ( s ) )
#define VectorMA( v, s, b, o ) ( ( o )[0] = ( v )[0] + ( b )[0] * ( s ), ( o )[1] = ( v )[1] + ( b )[1] * ( s ), ( o )[2] = ( v )[2] + ( b )[2] * ( s ) )
#define VectorClear( a ) ( ( a )[0] = ( a )[1] = ( a )[2] = 0 )
#define CrossProduct( v1, v2, cross ) ( ( cross )[0] = ( v1 )[1] * ( v2 )[2] - ( v1 )[2] * ( v2 )[1], \
	( cross )[1] = ( v1 )[2] * ( v2 )[0] - ( v1 )[0] * ( v2 )[2], ( cross )[2] = ( v1 )[0] * ( v2 )[1] - ( v1 )[1] * ( v2 )[0] )
#define Q_fabs fabsf
#define Com_Memcpy memcpy
#define Com_Memset memset
#define assert( x ) ( (void)0 )
#define Q3_VM_NOT
#define REFENTITYNUM_WORLD 2047
#define MAX_REFENTITIES 64
typedef enum { RT_MODEL, RT_SPRITE, RT_PORTALSURFACE = 7, RT_BEAM } refEntityType_t;
typedef struct { vec3_t normal; float dist; byte type, signbits, pad[2]; } cplane_t;
typedef struct { vec3_t origin; vec3_t axis[3]; } orientation_t;
typedef struct {
	refEntityType_t reType;
	vec3_t origin;
	vec3_t axis[3];
	vec3_t oldorigin;
	int oldframe;
	int frame;
	int skinNum;
} refEntity_t;
typedef struct { refEntity_t e; } trRefEntity_t;
typedef struct { int type; } surfaceType_t_;
typedef int surfaceType_t;
typedef struct { surfaceType_t *surface; } drawSurf_t;
typedef struct { orientation_t or; } viewParms_t;
typedef struct { int num_entities; int time; trRefEntity_t entities[MAX_REFENTITIES]; } refdef_t;
typedef struct {
	int currentEntityNum;
	trRefEntity_t *currentEntity;
	orientation_t or;
	viewParms_t viewParms;
	refdef_t refdef;
} trGlobals_t;
extern trGlobals_t tr;
void R_PlaneForSurface( surfaceType_t *surfType, cplane_t *plane );
void R_RotateForEntity( const trRefEntity_t *ent, const viewParms_t *viewParms, orientation_t *or );
void R_LocalNormalToWorld( const vec3_t local, vec3_t world );
static void AxisCopy( vec3_t in[3], vec3_t out[3] ) { memcpy( out, in, 9 * sizeof( float ) ); }
void PerpendicularVector( vec3_t dst, const vec3_t src );
void RotatePointAroundVector( vec3_t dst, const vec3_t dir, const vec3_t point, float degrees );
