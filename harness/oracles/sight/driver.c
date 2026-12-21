/*
 * C side of the sight oracle. R_PointInLeaf and R_inPVS are not written
 * here: check.py cuts them out of the unchanged tr_world.c into
 * extracted.c. This file gives them the world they read, built from the
 * map as R_LoadNodesAndLeafs does, and rows of visibility as cm_load.c and
 * CM_ClusterPVS give them.
 *
 * Usage: driver MAP POINTS. POINTS holds pairs of three floats. Prints, per
 * pair, the clusters of both points and the answer, or '-' where C reads
 * outside the row (a second point outside every cluster).
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>

typedef unsigned char byte;
typedef enum { qfalse, qtrue } qboolean;
typedef float vec3_t[3];
#define ERR_DROP 1
#define DotProduct(a, b) ((a)[0] * (b)[0] + (a)[1] * (b)[1] + (a)[2] * (b)[2])

typedef struct { vec3_t normal; float dist; } cplane_t;
typedef struct mnode_s {
	int contents; // -1 for nodes
	cplane_t *plane;
	struct mnode_s *children[2];
	int cluster;
} mnode_t;

static struct { struct { mnode_t *nodes; } *world; } tr;
static struct { mnode_t *nodes; } s_world;

static byte *s_vis; static int s_clusters, s_rowBytes, s_vised;

static void Error( int level, const char *fmt, ... ) { (void)level; printf( "ERROR %s\n", fmt ); exit( 2 ); }
static byte *CM_ClusterPVS( int cluster ) {
	if ( cluster < 0 || cluster >= s_clusters || !s_vised ) {
		return s_vis;
	}
	return s_vis + cluster * s_rowBytes;
}
static struct { void (*Error)( int, const char *, ... ); byte *(*CM_ClusterPVS)( int ); } ri = { Error, CM_ClusterPVS };

#include "extracted.c"

static int32_t Int( const byte *p ) { int32_t v; memcpy( &v, p, 4 ); return v; }

int main( int argc, char **argv ) {
	FILE *f = fopen( argv[1], "rb" );
	long len; byte *map; int i, j;
	fseek( f, 0, SEEK_END ); len = ftell( f ); fseek( f, 0, SEEK_SET );
	map = malloc( len ); fread( map, 1, len, f ); fclose( f );
#define LUMP(n, ofs, size) int ofs = Int( map + 8 + (n) * 8 ), size = Int( map + 12 + (n) * 8 )
	LUMP( 2, planeOfs, planeLen );
	LUMP( 3, nodeOfs, nodeLen );
	LUMP( 4, leafOfs, leafLen );
	LUMP( 16, visOfs, visLen );
	int numPlanes = planeLen / 16, numNodes = nodeLen / 36, numLeafs = leafLen / 48;
	cplane_t *planes = calloc( numPlanes + 1, sizeof( cplane_t ) );
	mnode_t *nodes = calloc( numNodes + numLeafs, sizeof( mnode_t ) );
	for ( i = 0; i < numPlanes; i++ ) {
		memcpy( planes[i].normal, map + planeOfs + i * 16, 12 );
		memcpy( &planes[i].dist, map + planeOfs + i * 16 + 12, 4 );
	}
	for ( i = 0; i < numNodes; i++ ) {
		const byte *in = map + nodeOfs + i * 36;
		nodes[i].contents = -1;
		nodes[i].plane = planes + Int( in );
		for ( j = 0; j < 2; j++ ) {
			int p = Int( in + 4 + j * 4 );
			nodes[i].children[j] = p >= 0 ? nodes + p : nodes + numNodes + ( -1 - p );
		}
	}
	int maxCluster = -1;
	for ( i = 0; i < numLeafs; i++ ) {
		nodes[numNodes + i].contents = 0;
		nodes[numNodes + i].cluster = Int( map + leafOfs + i * 48 );
		if ( nodes[numNodes + i].cluster > maxCluster ) maxCluster = nodes[numNodes + i].cluster;
	}
	s_world.nodes = nodes;
	tr.world = (void *)&s_world;
	// cm_load.c CMod_LoadVisibility
	if ( !visLen ) {
		s_clusters = maxCluster + 1;
		s_rowBytes = ( s_clusters + 31 ) & ~31;
		s_vis = malloc( s_rowBytes + 1 ); memset( s_vis, 255, s_rowBytes + 1 );
		s_vised = 0;
	} else {
		s_clusters = Int( map + visOfs ); s_rowBytes = Int( map + visOfs + 4 );
		s_vis = map + visOfs + 8; s_vised = 1;
	}

	f = fopen( argv[2], "rb" );
	float pair[6];
	while ( fread( pair, sizeof( float ), 6, f ) == 6 ) {
		int c1 = R_PointInLeaf( pair )->cluster, c2 = R_PointInLeaf( pair + 3 )->cluster;
		if ( c2 < 0 ) {
			printf( "%d %d -\n", c1, c2 );
		} else {
			printf( "%d %d %d\n", c1, c2, R_inPVS( pair, pair + 3 ) );
		}
	}
	return 0;
}
