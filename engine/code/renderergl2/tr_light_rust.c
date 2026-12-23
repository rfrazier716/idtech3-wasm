/*
 * idtech3-wasm: the light at a point on top of rust/render.
 *
 * Included by tr_light.c in place of its own code for this, which it still
 * contains as the reference (IDT3_C_LIGHTING). C reads the map and knows the
 * cvars and the entities; Rust keeps the light grid and does the rest.
 */
#include "tr_light_rust.h"

/*
 * Dynamic lights seen from a moved body (doors, platforms, models): where they
 * are in its space, and which may reach a door or platform. C marks the
 * surfaces with the answer.
 */
void R_TransformDlights( int count, dlight_t *dl, orientationr_t *or ) {
	idt3_rs_lights_place( dl, count, or->origin, or->axis[0] );
}

void R_DlightBmodel( bmodel_t *bmodel ) {
	const int	mask = (int)idt3_rs_lights_near_box( tr.refdef.dlights, tr.refdef.num_dlights,
					tr.or.origin, tr.or.axis[0], bmodel->bounds[0] );
	int			i;

	tr.currentEntity->needDlights = ( mask != 0 );

	// every surface gets the bits; those the view draws get their own later
	for ( i = 0; i < bmodel->numSurfaces; i++ ) {
		const msurface_t	*surf = tr.world->surfaces + bmodel->firstSurface + i;

		switch ( *surf->data ) {
		case SF_FACE:
		case SF_GRID:
		case SF_TRIANGLES:
			( (srfBspSurface_t *)surf->data )->dlightBits = mask;
			break;
		default:
			break;
		}
	}
}

// NULL if the world has none. Made when it is first needed, which is while the
// map loads, for its vertices.
static idt3_light_grid_t *LightGridOf( world_t *world ) {
	// To be freed: loading another map clears the world
	static idt3_light_grid_t	*last;
	idt3_light_layout_t			layout;

	if ( !world || world->lightGrid || !world->lightGridData ) {
		return world ? world->lightGrid : NULL;
	}
	if ( last ) {
		idt3_rs_light_free( last );
	}
	VectorCopy( world->lightGridOrigin, layout.origin );
	VectorCopy( world->lightGridInverseSize, layout.cellsPerUnit );
	VectorCopy( world->lightGridBounds, layout.count );
	layout.samples = world->lightGridData;
	layout.fineColors = world->lightGrid16;
	layout.sines = tr.sinTable;
	world->lightGrid = last = idt3_rs_light_new( &layout );
	return last;
}

static qboolean SampleLight( const vec3_t point, idt3_light_t *light ) {
	const idt3_light_grid_t	*grid = LightGridOf( tr.world );

	if ( !grid ) {
		return qfalse;
	}
	idt3_rs_light_at( grid, point, light );
	VectorScale( light->ambient, r_ambientScale->value, light->ambient );
	VectorScale( light->directed, r_directedScale->value, light->directed );
	return qtrue;
}

void R_SetupEntityLighting( const trRefdef_t *refdef, trRefEntity_t *ent ) {
	// models of several parts, or sunk into the ground, say where to look
	const float		*point = ( ent->e.renderfx & RF_LIGHTING_ORIGIN ) ? ent->e.lightingOrigin : ent->e.origin;
	idt3_light_t	light;
	int				i;

	if ( ent->lightingCalculated ) {
		return;
	}
	ent->lightingCalculated = qtrue;

	if ( ( refdef->rdflags & RDF_NOWORLDMODEL ) || !SampleLight( point, &light ) ) {
		for ( i = 0; i < 3; i++ ) {
			light.ambient[i] = light.directed[i] = tr.identityLight * 150;
		}
		VectorCopy( tr.sunDirection, light.toward );
	}
	idt3_rs_light_add_lamps( &light, tr.identityLight * 32, point, refdef->dlights, refdef->num_dlights );

	VectorCopy( light.ambient, ent->ambientLight );
	VectorCopy( light.directed, ent->directedLight );
	VectorCopy( light.toward, ent->lightDir );
	for ( i = 0; i < 3; i++ ) {
		ent->modelLightDir[i] = DotProduct( light.toward, ent->e.axis[i] );
	}
	if ( r_debugLight->integer ) {
		LogLight( ent );
	}
}

int R_LightForPoint( vec3_t point, vec3_t ambientLight, vec3_t directedLight, vec3_t lightDir ) {
	idt3_light_t	light;

	if ( !SampleLight( point, &light ) ) {
		return qfalse;
	}
	VectorCopy( light.ambient, ambientLight );
	VectorCopy( light.directed, directedLight );
	VectorCopy( light.toward, lightDir );
	return qtrue;
}

int R_LightDirForPoint( vec3_t point, vec3_t lightDir, vec3_t normal, world_t *world ) {
	const idt3_light_grid_t	*grid = LightGridOf( world );

	if ( !grid ) {
		return qfalse;
	}
	idt3_rs_light_toward( grid, point, normal, lightDir );
	return qtrue;
}

// The light probe a point is closest to, counted from 1, or 0 for none (also
// when probes are off).
int R_CubemapForPoint( vec3_t point ) {
	if ( !r_cubeMapping->integer || tr.numCubemaps <= 0 ) {
		return 0;
	}
	return idt3_rs_probe_nearest( tr.cubemaps[0].origin, sizeof( cubemap_t ), tr.numCubemaps, point,
		(float)WORLD_SIZE * (float)WORLD_SIZE );
}
