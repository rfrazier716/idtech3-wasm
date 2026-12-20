/* Do-nothing collision stub for the negative test: must fail every section. */
#include "host.h"

int c_pointcontents;
int c_traces, c_brush_traces, c_patch_traces;

void CM_LoadMap( const char *name, qboolean clientload, int *checksum ) {
	(void)name;
	(void)clientload;
	if ( checksum ) {
		*checksum = 0;
	}
}

void CM_ClearMap( void ) {}
clipHandle_t CM_InlineModel( int index ) { return index; }
clipHandle_t CM_TempBoxModel( const vec3_t mins, const vec3_t maxs, int capsule ) {
	(void)mins; (void)maxs; (void)capsule;
	return 0;
}
void CM_ModelBounds( clipHandle_t model, vec3_t mins, vec3_t maxs ) {
	(void)model;
	VectorClear( mins );
	VectorClear( maxs );
}
int CM_NumClusters( void ) { return 0; }
int CM_NumInlineModels( void ) { return 0; }
char *CM_EntityString( void ) { return NULL; }
int CM_PointContents( const vec3_t p, clipHandle_t model ) { (void)p; (void)model; return 0; }
int CM_TransformedPointContents( const vec3_t p, clipHandle_t model, const vec3_t origin, const vec3_t angles ) {
	(void)p; (void)model; (void)origin; (void)angles;
	return 0;
}
void CM_BoxTrace( trace_t *results, const vec3_t start, const vec3_t end,
				  vec3_t mins, vec3_t maxs, clipHandle_t model, int brushmask, int capsule ) {
	(void)start; (void)mins; (void)maxs; (void)model; (void)brushmask; (void)capsule;
	Com_Memset( results, 0, sizeof( *results ) );
	results->fraction = 1.0f;
	VectorCopy( end, results->endpos );
}
void CM_TransformedBoxTrace( trace_t *results, const vec3_t start, const vec3_t end,
							 vec3_t mins, vec3_t maxs, clipHandle_t model, int brushmask,
							 const vec3_t origin, const vec3_t angles, int capsule ) {
	(void)origin; (void)angles;
	CM_BoxTrace( results, start, end, mins, maxs, model, brushmask, capsule );
}
byte *CM_ClusterPVS( int cluster ) { (void)cluster; return NULL; }
int CM_PointLeafnum( const vec3_t p ) { (void)p; return 0; }
int CM_BoxLeafnums( const vec3_t mins, const vec3_t maxs, int *list, int listsize, int *lastLeaf ) {
	(void)mins; (void)maxs; (void)list; (void)listsize;
	if ( lastLeaf ) *lastLeaf = 0;
	return 0;
}
int CM_LeafCluster( int leafnum ) { (void)leafnum; return 0; }
int CM_LeafArea( int leafnum ) { (void)leafnum; return 0; }
void CM_AdjustAreaPortalState( int area1, int area2, qboolean open ) {
	(void)area1; (void)area2; (void)open;
}
qboolean CM_AreasConnected( int area1, int area2 ) { (void)area1; (void)area2; return qfalse; }
int CM_WriteAreaBits( byte *buffer, int area ) { (void)buffer; (void)area; return 0; }
void CM_DrawDebugSurface( void (*drawPoly)(int color, int numPoints, float *points) ) { (void)drawPoly; }
