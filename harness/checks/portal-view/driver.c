// Runs the real R_GetPortalOrientations of tr_main.c (with PerpendicularVector
// and RotatePointAroundVector of q_math.c, extracted by check.py into
// portal_c.inc) on seeded surfaces and scenes of portal entities, and prints,
// as bit patterns, each input and the answer.
#include "stand_in.h"

trGlobals_t tr;
static cplane_t standing;
static vec3_t shift;
static uint64_t state;
static uint32_t next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (uint32_t)( state >> 33 );
}
static float pick( float scale ) {
	uint32_t k = next32();
	float v = ( (int)( next32() % 2000001 ) - 1000000 ) * 0.000001f * scale;
	if ( ( k & 31 ) == 0 ) v = 0;
	if ( ( k & 31 ) == 1 ) v = -0.0f;
	return v;
}
static uint32_t bits( float f ) { uint32_t u; memcpy( &u, &f, 4 ); return u; }
static void pf( float f ) { printf( " %08x", bits( f ) ); }

void R_PlaneForSurface( surfaceType_t *surfType, cplane_t *plane ) { *plane = standing; }
void R_RotateForEntity( const trRefEntity_t *ent, const viewParms_t *viewParms, orientation_t *o ) {
	VectorCopy( shift, o->origin );
}
// The turn the check's stand-in gives an entity's plane, which the Rust
// example repeats: it must not depend on anything but the normal.
void R_LocalNormalToWorld( const vec3_t local, vec3_t world ) {
	world[0] = -local[1];
	world[1] = local[0] * 0.5f;
	world[2] = local[2];
}

#include "portal_c.inc"

int main( int argc, char **argv ) {
	int seed = argc > 1 ? atoi( argv[1] ) : 1;
	int queries = argc > 2 ? atoi( argv[2] ) : 20000;
	int q, i, j, a;
	state = (uint64_t)seed * 0x9E3779B97F4A7C15ULL;
	for ( q = 0; q < queries; q++ ) {
		uint32_t k = next32();
		int entityNum = ( k & 1 ) ? 3 : REFENTITYNUM_WORLD;
		drawSurf_t ds;
		orientation_t surface, camera;
		vec3_t pvs = { 123.0f, 456.0f, 789.0f };
		qboolean mirror = 7, ret;
		float len;
		cplane_t original, plane;
		for ( j = 0; j < 3; j++ ) standing.normal[j] = pick( 1 );
		len = sqrtf( DotProduct( standing.normal, standing.normal ) );
		if ( len == 0 ) { standing.normal[0] = 1; len = 1; }
		if ( ( k & 6 ) != 0 ) for ( j = 0; j < 3; j++ ) standing.normal[j] /= len;
		standing.dist = pick( 2000 );
		for ( j = 0; j < 3; j++ ) shift[j] = pick( 500 );
		tr.refdef.time = (int)( next32() % 4000000 );
		tr.refdef.num_entities = 1 + next32() % ( MAX_REFENTITIES - 1 );
		original = standing;
		if ( entityNum != REFENTITYNUM_WORLD ) {
			R_LocalNormalToWorld( original.normal, plane.normal );
			plane.dist = original.dist + DotProduct( plane.normal, shift );
			original.dist = original.dist + DotProduct( original.normal, shift );
		} else plane = original;
		for ( i = 0; i < tr.refdef.num_entities; i++ ) {
			refEntity_t *e = &tr.refdef.entities[i].e;
			uint32_t m = next32();
			e->reType = ( m % 4 ) ? RT_PORTALSURFACE : RT_SPRITE;
			for ( j = 0; j < 3; j++ )
				e->origin[j] = ( m & 8 ) ? original.normal[j] * original.dist + pick( 90 ) : pick( 3000 );
			for ( j = 0; j < 3; j++ ) e->oldorigin[j] = ( m & 16 ) ? e->origin[j] : pick( 3000 );
			for ( a = 0; a < 3; a++ ) for ( j = 0; j < 3; j++ ) e->axis[a][j] = pick( 1 );
			e->oldframe = ( m & 32 ) ? (int)( next32() % 3 ) : 0;
			e->frame = ( m & 64 ) ? (int)( next32() % 400 ) - 100 : 0;
			e->skinNum = ( m & 128 ) ? (int)( next32() % 721 ) - 360 : 0;
		}
		ds.surface = NULL;
		printf( "q %d %d %d", entityNum != REFENTITYNUM_WORLD, tr.refdef.time, tr.refdef.num_entities );
		for ( j = 0; j < 3; j++ ) pf( standing.normal[j] );
		pf( standing.dist );
		for ( j = 0; j < 3; j++ ) pf( shift[j] );
		for ( i = 0; i < tr.refdef.num_entities; i++ ) {
			refEntity_t *e = &tr.refdef.entities[i].e;
			printf( " |%d", e->reType == RT_PORTALSURFACE );
			for ( j = 0; j < 3; j++ ) pf( e->origin[j] );
			for ( j = 0; j < 3; j++ ) pf( e->oldorigin[j] );
			for ( a = 0; a < 3; a++ ) for ( j = 0; j < 3; j++ ) pf( e->axis[a][j] );
			printf( " %d %d %d", e->oldframe, e->frame, e->skinNum );
		}
		memset( &surface, 0, sizeof( surface ) );
		memset( &camera, 0, sizeof( camera ) );
		ret = R_GetPortalOrientations( &ds, entityNum, &surface, &camera, pvs, &mirror );
		printf( " = %d %d", ret, ret ? mirror : -1 );
		if ( ret ) {
			for ( j = 0; j < 3; j++ ) pf( surface.origin[j] );
			for ( a = 0; a < 3; a++ ) for ( j = 0; j < 3; j++ ) pf( surface.axis[a][j] );
			for ( j = 0; j < 3; j++ ) pf( camera.origin[j] );
			for ( a = 0; a < 3; a++ ) for ( j = 0; j < 3; j++ ) pf( camera.axis[a][j] );
			for ( j = 0; j < 3; j++ ) pf( pvs[j] );
		}
		printf( "\n" );
	}
	printf( "done\n" );
	return 0;
}
