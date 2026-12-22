/* C reference for trap_R_inPVS: R_PointInLeaf + R_inPVS of
 * engine/code/renderergl2/tr_world.c, run on the tree cm_load.c read from the
 * same lumps (the renderer's planes, nodes and leaves are the same numbers),
 * with the rows of cm_test.c CM_ClusterPVS, exactly as R_inPVS asked them.
 *
 * One line differs on purpose: a target outside the map (cluster -1) made C
 * read the byte before the row; Rust answers "not seen" and so does this. */
#include "host.h"
#include "qcommon/cm_local.h"

static int RendererCluster( const vec3_t p ) {
	int		num = 0;
	float	d;

	while ( num >= 0 ) {
		const cNode_t *node = cm.nodes + num;
		d = DotProduct( p, node->plane->normal ) - node->plane->dist;
		num = ( d > 0 ) ? node->children[0] : node->children[1];
	}
	return cm.leafs[-1 - num].cluster;
}

qboolean CM_InViewPVS( const vec3_t p1, const vec3_t p2 ) {
	const byte	*vis;
	int			cluster;

	if ( !cm.numNodes ) {
		Com_Error( ERR_DROP, "R_PointInLeaf: bad model" );
	}
	vis = CM_ClusterPVS( RendererCluster( p1 ) );
	cluster = RendererCluster( p2 );
	if ( cluster < 0 ) {
		return qfalse; /* the deliberate difference, see above */
	}
	if ( !( vis[cluster >> 3] & ( 1 << ( cluster & 7 ) ) ) ) {
		return qfalse;
	}
	return qtrue;
}
