/* Do-nothing view-PVS stub for the negative test: a map loads, nothing is seen. */
#include "host.h"

void CM_LoadMap( const char *name, qboolean clientload, int *checksum ) {
	(void)name; (void)clientload;
	if ( checksum ) {
		*checksum = 0;
	}
}
void CM_ClearMap( void ) {}
clipHandle_t CM_InlineModel( int index ) { return index; }
void CM_ModelBounds( clipHandle_t model, vec3_t mins, vec3_t maxs ) {
	(void)model;
	VectorClear( mins );
	VectorClear( maxs );
}
int CM_NumClusters( void ) { return 0; }
qboolean CM_InViewPVS( const vec3_t p1, const vec3_t p2 ) { (void)p1; (void)p2; return qfalse; }
