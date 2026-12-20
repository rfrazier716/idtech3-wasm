/*
 * idtech3-wasm: impact marks on top of rust/render, in place of tr_marks.c.
 *
 * C decides which surfaces take marks and hands over their triangles after a
 * map is loaded. They come from C because patches are subdivided and stitched
 * there. Rust does the rest.
 */
#include "tr_local.h"
#include "tr_marks_rust.h"

// Of the last map loaded. Not on the hunk, so clearing that does no harm.
static idt3_marks_t *s_marks;

void R_LoadMarkSurfaces( const void *map, long length ) {
	int		i;

	// Also what a map left behind whose loading ended in an error
	if ( s_marks ) {
		idt3_rs_marks_free( s_marks );
	}
	s_marks = idt3_rs_marks_new( map, length );
	if ( !s_marks ) {
		ri.Printf( PRINT_WARNING, "WARNING: %s is damaged, there will be no impact marks\n", tr.world->name );
		return;
	}

	for ( i = 0; i < tr.world->numsurfaces; i++ ) {
		const msurface_t		*surface = &tr.world->surfaces[i];
		const srfBspSurface_t	*data = (const srfBspSurface_t *)surface->data;
		idt3_mark_surface_t		marked = { 0 };

		if ( ( surface->shader->surfaceFlags & ( SURF_NOIMPACT | SURF_NOMARKS ) )
			|| ( surface->shader->contentFlags & CONTENTS_FOG ) ) {
			continue;
		}
		switch ( *surface->data ) {
		case SF_FACE:		marked.shape = IDT3_MARKS_FLAT; break;
		case SF_GRID:		marked.shape = IDT3_MARKS_CURVED; break;
		case SF_TRIANGLES:	marked.shape = IDT3_MARKS_MESH; break;
		default:			continue;
		}
		VectorCopy( data->cullPlane.normal, marked.normal );
		marked.dist = data->cullPlane.dist;
		marked.vertices = data->verts;
		marked.vertexSize = sizeof( data->verts[0] );
		marked.numVertices = data->numVerts;
		marked.indexes = data->indexes;
		marked.numIndexes = data->numIndexes;
		idt3_rs_marks_add( s_marks, i, &marked );
	}
}

int R_MarkFragments( int numPoints, const vec3_t *points, const vec3_t projection,
				   int maxPoints, vec3_t pointBuffer, int maxFragments, markFragment_t *fragmentBuffer ) {
	idt3_mark_query_t	query;

	if ( numPoints <= 0 || !tr.world || !s_marks ) {
		return 0;
	}
	query.polygon = points;
	query.numCorners = numPoints;
	VectorCopy( projection, query.path );
	query.meshes = r_marksOnTriangleMeshes->integer;
	query.maxPoints = MAX( maxPoints, 0 );
	query.maxFragments = MAX( maxFragments, 0 );
	return idt3_rs_marks_project( s_marks, &query, (vec3_t *)pointBuffer, fragmentBuffer );
}
