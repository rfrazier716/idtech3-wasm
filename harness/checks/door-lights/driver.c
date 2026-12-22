/*
 * Dynamic lights seen from a moved body: R_TransformDlights and R_DlightBmodel
 * of renderergl2/tr_light.c. Linked once with the C code (IDT3_C_LIGHTING) and
 * once with the product's (tr_light_rust.c, asking rust/render); every line
 * printed has to be equal.
 *
 * usage: driver FAULT CASES
 * One line per case: a hash of everything the case wrote (light places bit for
 * bit, the light bits of each surface, the entity's flag). Then what was seen
 * and "done".
 */
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_local.h"

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;
int				qglesMajorVersion = 3;

static cvar_t	zero;
cvar_t	*r_cubeMapping = &zero, *r_ambientScale = &zero, *r_directedScale = &zero, *r_debugLight = &zero;

static unsigned long long state = 0x2545F4914F6CDD1DULL;
static unsigned next32( void ) {
	state = state * 6364136223846793005ULL + 1442695040888963407ULL;
	return (unsigned)( state >> 33 );
}
static float unit( void ) { return ( next32() & 0xffffff ) / 16777216.0f; }
static float range( float a, float b ) { return a + ( b - a ) * unit(); }
static float odd( void ) {
	static const float v[] = { 0.0f, -0.0f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e30f, -1e30f, 1e-30f };
	return v[ next32() % 8 ];
}

static unsigned long long hash;
static void Mix( const void *data, int bytes ) {
	const unsigned char *p = data;
	for ( int i = 0; i < bytes; i++ ) hash = ( hash ^ p[i] ) * 0x100000001B3ULL;
}

#define SURFACES	24

static dlight_t			lights[MAX_DLIGHTS + 4];
static srfBspSurface_t	faces[SURFACES];
static surfaceType_t	others[SURFACES];
static msurface_t		surfaces[SURFACES];
static world_t			world;
static trRefEntity_t	entity;

static void RandomPlace( orientationr_t *or, unsigned k ) {
	for ( int i = 0; i < 3; i++ ) or->origin[i] = range( -4000, 4000 );
	if ( k & 1 ) {
		AnglesToAxis( (vec3_t){ range( -180, 180 ), range( -180, 180 ), range( -180, 180 ) }, or->axis );
	} else if ( k & 2 ) {
		for ( int i = 0; i < 3; i++ ) for ( int j = 0; j < 3; j++ ) or->axis[i][j] = ( i == j );
	} else {
		for ( int i = 0; i < 3; i++ ) for ( int j = 0; j < 3; j++ ) or->axis[i][j] = range( -2, 2 );
	}
	if ( k % 37 == 0 ) { float *p = &or->axis[0][0] + next32() % 9; *p = odd(); }
	if ( k % 41 == 0 ) or->origin[ next32() % 3 ] = odd();
}

int main( int argc, char **argv ) {
	int cases = argc > 2 ? atoi( argv[2] ) : 100000;
	int seenNone = 0, seenSome = 0, seenAll = 0, seenFull = 0, seenOdd = 0, seenBackEnd = 0;

	hostFault = argc > 1 ? atoi( argv[1] ) : 0;
	world.surfaces = surfaces;
	tr.world = &world;
	tr.currentEntity = &entity;
	tr.refdef.dlights = lights;

	for ( int c = 0; c < cases; c++ ) {
		const unsigned k = next32();
		bmodel_t bmodel;
		int count = k % 9 == 0 ? MAX_DLIGHTS : (int)( next32() % 12 );
		int i, j;

		hash = 0xCBF29CE484222325ULL;
		memset( lights, 0x5a, sizeof( lights ) );
		memset( faces, 0x6b, sizeof( faces ) );
		RandomPlace( &tr.or, k >> 8 );

		// a door near a few lights
		for ( i = 0; i < 3; i++ ) {
			const float a = range( -600, 600 ), b = a + range( 0, 300 );
			bmodel.bounds[0][i] = a;
			bmodel.bounds[1][i] = b;
		}
		if ( k % 53 == 1 ) bmodel.bounds[ next32() % 2 ][ next32() % 3 ] = odd();
		if ( k % 59 == 2 ) { vec3_t t; VectorCopy( bmodel.bounds[0], t ); VectorCopy( bmodel.bounds[1], bmodel.bounds[0] ); VectorCopy( t, bmodel.bounds[1] ); }
		bmodel.firstSurface = next32() % 8;
		bmodel.numSurfaces = next32() % ( SURFACES - 8 );
		for ( i = 0; i < SURFACES; i++ ) {
			static const surfaceType_t kinds[] = { SF_FACE, SF_GRID, SF_TRIANGLES, SF_MDV, SF_POLY, SF_FLARE };
			const surfaceType_t kind = kinds[ next32() % 6 ];
			faces[i].surfaceType = others[i] = kind;
			surfaces[i].data = ( kind == SF_FACE || kind == SF_GRID || kind == SF_TRIANGLES ) ? &faces[i].surfaceType : &others[i];
		}
		for ( i = 0; i < count; i++ ) {
			dlight_t *dl = &lights[i];
			vec3_t local;
			for ( j = 0; j < 3; j++ ) local[j] = range( bmodel.bounds[0][j] - 500, bmodel.bounds[1][j] + 500 );
			// put the light there in the world, so that near and far both occur
			VectorCopy( tr.or.origin, dl->origin );
			for ( j = 0; j < 3; j++ ) VectorMA( dl->origin, local[j], tr.or.axis[j], dl->origin );
			dl->radius = next32() % 13 == 0 ? odd() : range( 0, 400 );
			if ( next32() % 97 == 0 ) dl->origin[ next32() % 3 ] = odd();
			for ( j = 0; j < 3; j++ ) dl->color[j] = unit();
		}
		tr.refdef.num_dlights = k % 211 == 3 ? -1 : count;
		entity.needDlights = (qboolean)0x77;

		if ( k % 5 == 4 ) {
			// the back end: only the places
			orientationr_t or;
			RandomPlace( &or, next32() );
			R_TransformDlights( tr.refdef.num_dlights, lights, &or );
			seenBackEnd++;
		} else {
			R_DlightBmodel( &bmodel );
			Mix( &entity.needDlights, sizeof( entity.needDlights ) );
			for ( i = 0; i < SURFACES; i++ ) {
				Mix( &faces[i].surfaceType, sizeof( faces[i].surfaceType ) );
				Mix( &faces[i].dlightBits, sizeof( faces[i].dlightBits ) );
			}
			{
				int mask = 0, any = 0;
				for ( i = 0; i < SURFACES; i++ ) {
					if ( i >= bmodel.firstSurface && i < bmodel.firstSurface + bmodel.numSurfaces && surfaces[i].data == &faces[i].surfaceType ) {
						mask = faces[i].dlightBits; any = 1;
					}
				}
				if ( any && count > 0 ) {
					if ( mask == 0 ) seenNone++;
					else if ( mask == (int)( count >= 32 ? 0xffffffffu : ( 1u << count ) - 1 ) ) { seenAll++; if ( count == MAX_DLIGHTS ) seenFull++; }
					else seenSome++;
				}
			}
		}
		for ( i = 0; i < MAX_DLIGHTS + 4; i++ ) {
			for ( j = 0; j < 3; j++ ) {
				float t = lights[i].transformed[j];
				if ( t != t ) { seenOdd++; t = 0.0f / 0.0f; }	// every not-a-number is one
				Mix( &t, sizeof( t ) );
			}
		}
		printf( "%d %016llx\n", c, hash );
	}
	printf( "seen: none, some, all, all 32, not a number, back end: %d %d %d %d %d %d\n",
		seenNone, seenSome, seenAll, seenFull, seenOdd, seenBackEnd );
	printf( "done\n" );
	return 0;
}
