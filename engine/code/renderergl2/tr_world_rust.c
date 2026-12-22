/*
 * idtech3-wasm: which surfaces of the map a view draws, on top of rust/render.
 *
 * Included by tr_world.c in place of its own code for this (R_MarkLeaves,
 * R_RecursiveWorldNode, the world part of R_AddWorldSurfaces), which it still
 * contains as the reference (IDT3_C_WORLD). C knows the cvars, the view and
 * the surfaces' drawing data; Rust keeps the tree, the clusters seen and the
 * culling, and answers with surface numbers. Doors and platforms (brush
 * models) are still culled by R_AddWorldSurface here.
 */
#include "tr_world_rust.h"

static void SightPlane( const cplane_t *in, idt3_sight_plane_t *out ) {
	VectorCopy( in->normal, out->normal );
	out->dist = in->dist;
}

static idt3_sight_t *MakeSight( world_t *world ) {
	idt3_sight_split_t		*splits;
	idt3_sight_leaf_t		*leaves;
	idt3_sight_surface_t	*surfaces;
	idt3_sight_layout_t		layout;
	idt3_sight_t			*sight;
	const int				numSplits = world->numDecisionNodes;
	const int				numLeaves = world->numnodes - world->numDecisionNodes;
	int						i, j;

	splits = ri.Malloc( sizeof( *splits ) * ( numSplits + 1 ) );
	leaves = ri.Malloc( sizeof( *leaves ) * ( numLeaves + 1 ) );
	surfaces = ri.Malloc( sizeof( *surfaces ) * ( world->numsurfaces + 1 ) );

	for ( i = 0; i < numSplits; i++ ) {
		const mnode_t	*node = &world->nodes[i];

		SightPlane( node->plane, &splits[i].plane );
		VectorCopy( node->mins, splits[i].mins );
		VectorCopy( node->maxs, splits[i].maxs );
		for ( j = 0; j < 2; j++ ) {
			const int n = node->children[j] - world->nodes;

			splits[i].children[j] = n < numSplits ? n : -1 - ( n - numSplits );
		}
	}
	for ( i = 0; i < numLeaves; i++ ) {
		const mnode_t	*leaf = &world->nodes[numSplits + i];

		VectorCopy( leaf->mins, leaves[i].mins );
		VectorCopy( leaf->maxs, leaves[i].maxs );
		leaves[i].cluster = leaf->cluster;
		leaves[i].area = leaf->area;
		leaves[i].firstSurface = leaf->firstmarksurface;
		leaves[i].numSurfaces = leaf->nummarksurfaces;
	}
	for ( i = 0; i < world->numsurfaces; i++ ) {
		const msurface_t		*in = &world->surfaces[i];
		idt3_sight_surface_t	*out = &surfaces[i];

		Com_Memset( out, 0, sizeof( *out ) );
		switch ( *in->data ) {
		case SF_FACE:		out->fabric = IDT3_SIGHT_FACE; break;
		case SF_GRID:		out->fabric = IDT3_SIGHT_CURVE; break;
		case SF_TRIANGLES:	out->fabric = IDT3_SIGHT_SOUP; break;
		case SF_FLARE:		out->fabric = IDT3_SIGHT_FLARE; break;
		default:			out->fabric = IDT3_SIGHT_OTHER; break;
		}
		out->reach = ( in->cullinfo.type & CULLINFO_BOX ? IDT3_SIGHT_BOX : 0 )
			| ( in->cullinfo.type & CULLINFO_SPHERE ? IDT3_SIGHT_BALL : 0 )
			| ( in->cullinfo.type & CULLINFO_PLANE ? IDT3_SIGHT_PLANE : 0 );
		out->facing = in->shader->cullType;
		SightPlane( &in->cullinfo.plane, &out->plane );
		VectorCopy( in->cullinfo.bounds[0], out->bounds[0] );
		VectorCopy( in->cullinfo.bounds[1], out->bounds[1] );
		VectorCopy( in->cullinfo.localOrigin, out->center );
		out->radius = in->cullinfo.radius;
	}

	layout.splits = splits;
	layout.numSplits = numSplits;
	layout.leaves = leaves;
	layout.numLeaves = numLeaves;
	layout.leafSurfaces = world->marksurfaces;
	layout.numLeafSurfaces = world->nummarksurfaces;
	layout.surfaces = surfaces;
	layout.numSurfaces = world->numsurfaces;
	layout.worldSurfaces = world->numWorldSurfaces;
	layout.clusters = world->numClusters;
	layout.vis = world->vis;
	layout.visBytes = world->vis && world->visBytes > 0 ? world->visBytes : 0;
	layout.clusterBytes = world->clusterBytes;
	sight = idt3_rs_sight_new( &layout );

	ri.Free( splits );
	ri.Free( leaves );
	ri.Free( surfaces );
	if ( !sight ) {
		ri.Error( ERR_DROP, "R_AddWorldSurfaces: %s has a broken tree", world->name );
	}
	return sight;
}

// Made at the first view of a map, when its surfaces have their materials.
static idt3_sight_t *SightOf( world_t *world ) {
	// To be freed: loading another map clears the world
	static idt3_sight_t	*last;

	if ( !world ) {
		ri.Error( ERR_DROP, "R_PointInLeaf: bad model" );
	}
	if ( !world->sight ) {
		if ( last ) {
			idt3_rs_sight_free( last );
			last = NULL;
		}
		world->sight = last = MakeSight( world );
	}
	return world->sight;
}

// The view as Rust is told of it; lights and shadows are filled in by the caller.
static void FillView( idt3_sight_view_t *view_, idt3_sight_glow_t *glows, idt3_sight_shade_t *shades ) {
#define view (*view_)
	int i;
	VectorCopy( tr.viewParms.pvsOrigin, view.pvsOrigin );
	VectorCopy( tr.or.viewOrigin, view.eye );
	VectorCopy( tr.viewParms.or.axis[0], view.forward );
	for ( i = 0; i < 5; i++ ) {
		SightPlane( &tr.viewParms.frustum[i], &view.frustum[i] );
	}
	Com_Memcpy( view.closedAreas, tr.refdef.areamask, sizeof( view.closedAreas ) );
	view.purpose = ( tr.viewParms.flags & VPF_DEPTHSHADOW ) ? IDT3_SIGHT_DEPTH
		: ( tr.viewParms.flags & VPF_SHADOWMAP ) ? IDT3_SIGHT_LAMP_SHADOW : IDT3_SIGHT_PICTURE;
	view.flags = ( tr.viewParms.flags & VPF_FARPLANEFRUSTUM ? IDT3_SIGHT_FAR_PLANE : 0 )
		| ( tr.viewParms.flags & VPF_ORTHOGRAPHIC ? IDT3_SIGHT_ORTHOGRAPHIC : 0 )
		| ( tr.refdef.areamaskModified ? IDT3_SIGHT_AREAS_CHANGED : 0 )
		| ( r_nocull->integer ? IDT3_SIGHT_NO_CULL : 0 )
		| ( r_nocurves->integer ? IDT3_SIGHT_NO_CURVES : 0 )
		| ( r_facePlaneCull->integer ? IDT3_SIGHT_FACE_CULL : 0 )
		| ( r_lockpvs->integer ? IDT3_SIGHT_LOCK_PVS : 0 )
		| ( r_showcluster->integer ? IDT3_SIGHT_SHOW_CLUSTER : 0 )
		| ( r_showcluster->modified ? IDT3_SIGHT_SHOW_CLUSTER_CHANGED : 0 );
	view.glows = glows;
	view.numGlows = tr.refdef.num_dlights;
	view.shades = shades;
	view.numShades = tr.refdef.num_pshadows;
#undef view
}

/*
=============
R_AddWorldSurfaces
=============
*/
void R_AddWorldSurfaces( void ) {
	idt3_sight_glow_t		glows[MAX_DLIGHTS];
	idt3_sight_shade_t		shades[MAX_DRAWN_PSHADOWS];
	idt3_sight_view_t		view;
	idt3_sight_selection_t	seen;
	idt3_sight_t			*sight;
	uint32_t				i;

	if ( !r_drawworld->integer ) {
		return;
	}
	if ( tr.refdef.rdflags & RDF_NOWORLDMODEL ) {
		return;
	}

	tr.currentEntityNum = REFENTITYNUM_WORLD;
	tr.shiftedEntityNum = tr.currentEntityNum << QSORT_REFENTITYNUM_SHIFT;

	sight = SightOf( tr.world );

	if ( tr.refdef.num_dlights > MAX_DLIGHTS ) {
		tr.refdef.num_dlights = MAX_DLIGHTS;
	}
	if ( tr.refdef.num_pshadows > MAX_DRAWN_PSHADOWS ) {
		tr.refdef.num_pshadows = MAX_DRAWN_PSHADOWS;
	}
	for ( i = 0; i < tr.refdef.num_dlights; i++ ) {
		VectorCopy( tr.refdef.dlights[i].origin, glows[i].origin );
		glows[i].radius = tr.refdef.dlights[i].radius;
	}
	for ( i = 0; i < tr.refdef.num_pshadows; i++ ) {
		const pshadow_t	*ps = &tr.refdef.pshadows[i];

		VectorCopy( ps->lightOrigin, shades[i].light );
		shades[i].lightRadius = ps->lightRadius;
		VectorCopy( ps->viewOrigin, shades[i].around );
		shades[i].aroundRadius = ps->viewRadius;
		SightPlane( &ps->cullPlane, &shades[i].behind );
	}

	FillView( &view, glows, shades );

	idt3_rs_sight_select( sight, &view, &seen );

	switch ( seen.note ) {
	case IDT3_SIGHT_NOTE_BACK:
		ri.Printf( PRINT_ALL, "found cluster:%i  area:%i  index:%i\n", seen.noteCluster, seen.noteArea, seen.noteSet );
		break;
	case IDT3_SIGHT_NOTE_ENTERED:
		ri.Printf( PRINT_ALL, "cluster:%i  area:%i\n", seen.noteCluster, seen.noteArea );
		break;
	}
	if ( seen.showClusterTaken ) {
		r_showcluster->modified = qfalse;
	}

	tr.pc.c_leafs += seen.leaves;
	VectorCopy( seen.bounds[0], tr.viewParms.visBounds[0] );
	VectorCopy( seen.bounds[1], tr.viewParms.visBounds[1] );

	// doors and platforms in the same view skip what leaves listed
	for ( i = 0; i < seen.numBeyond; i++ ) {
		tr.world->surfacesViewCount[seen.beyond[i]] = tr.viewCount;
	}

	for ( i = 0; i < seen.numDrawn; i++ ) {
		const idt3_sight_drawn_t	*drawn = &seen.drawn[i];
		msurface_t					*surf = tr.world->surfaces + drawn->surface;

		switch ( *surf->data ) {
		case SF_FACE:
		case SF_GRID:
		case SF_TRIANGLES:
			( (srfBspSurface_t *)surf->data )->dlightBits = drawn->glows;
			( (srfBspSurface_t *)surf->data )->pshadowBits = drawn->shades;
			break;
		default:
			break;
		}
		if ( drawn->glows ) {
			tr.pc.c_dlightSurfaces++;
		} else {
			tr.pc.c_dlightSurfacesCulled++;
		}
		R_AddDrawSurf( surf->data, surf->shader, surf->fogIndex, drawn->glows != 0, drawn->shades != 0,
			surf->cubemapIndex );
	}

	tr.refdef.dlightMask = seen.darkGlows;
}

/*
=================
R_AddBrushModelSurfaces

Doors and platforms: the surfaces of the model that no leaf listed in this
view, and which of them the view draws, with one light bit each.
=================
*/
void R_AddBrushModelSurfaces( trRefEntity_t *ent ) {
	idt3_sight_glow_t			glows[MAX_DLIGHTS];
	idt3_sight_shade_t			shades[MAX_DRAWN_PSHADOWS];
	idt3_sight_view_t			view;
	idt3_sight_door_t			door;
	const idt3_sight_drawn_t	*drawn;
	uint32_t					*surfaces;
	uint32_t					count, n, i;
	bmodel_t					*bmodel;
	model_t						*pModel;

	pModel = R_GetModelByHandle( ent->e.hModel );
	bmodel = pModel->bmodel;

	if ( R_CullLocalBox( bmodel->bounds ) == CULL_OUT ) {
		return;
	}

	R_SetupEntityLighting( &tr.refdef, ent );
	R_DlightBmodel( bmodel );

	surfaces = ri.Hunk_AllocateTempMemory( sizeof( *surfaces ) * ( bmodel->numSurfaces + 1 ) );
	count = 0;
	for ( i = 0; i < (uint32_t)bmodel->numSurfaces; i++ ) {
		const int surf = bmodel->firstSurface + i;

		if ( tr.world->surfacesViewCount[surf] != tr.viewCount ) {
			tr.world->surfacesViewCount[surf] = tr.viewCount;
			surfaces[count++] = surf;
		}
	}

	if ( tr.refdef.num_dlights > MAX_DLIGHTS ) {
		tr.refdef.num_dlights = MAX_DLIGHTS;
	}
	FillView( &view, glows, shades );
	view.numShades = 0;
	for ( i = 0; i < tr.refdef.num_dlights; i++ ) {
		VectorCopy( tr.refdef.dlights[i].origin, glows[i].origin );
		glows[i].radius = tr.refdef.dlights[i].radius;
	}
	VectorCopy( tr.or.origin, door.origin );
	for ( i = 0; i < 3; i++ ) {
		VectorCopy( tr.or.axis[i], door.axis[i] );
	}
	VectorCopy( tr.or.viewOrigin, door.eye );

	n = idt3_rs_sight_doors( SightOf( tr.world ), &view, &door, surfaces, count,
		tr.currentEntity->needDlights != 0, &drawn );
	ri.Hunk_FreeTempMemory( surfaces );

	for ( i = 0; i < n; i++ ) {
		msurface_t	*surf = tr.world->surfaces + drawn[i].surface;

		switch ( *surf->data ) {
		case SF_FACE:
		case SF_GRID:
		case SF_TRIANGLES:
			( (srfBspSurface_t *)surf->data )->dlightBits = drawn[i].glows;
			( (srfBspSurface_t *)surf->data )->pshadowBits = 0;
			break;
		default:
			break;
		}
		if ( drawn[i].glows ) {
			tr.pc.c_dlightSurfaces++;
		} else {
			tr.pc.c_dlightSurfacesCulled++;
		}
		R_AddDrawSurf( surf->data, surf->shader, surf->fogIndex, drawn[i].glows != 0, 0, surf->cubemapIndex );
	}
}
