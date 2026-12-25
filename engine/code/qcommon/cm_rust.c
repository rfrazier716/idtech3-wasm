/*
 * idtech3-wasm: the CM_* interface on top of rust/collision.
 * Replaces cm_load.c, cm_patch.c, cm_polylib.c, cm_test.c, and cm_trace.c,
 * which stay in engine/code/qcommon/ as the reference.
 * What stays here: map file loading via FS_ReadFile, cvars, Com_Error calls
 * (after Rust returns), debug stats globals, AngleVectors for transformed
 * queries, and BotDrawDebugPolygons fallback.
 */
#include "cm_rust.h"

int			c_pointcontents;
int			c_traces, c_brush_traces, c_patch_traces;

static cvar_t			*cm_noAreas;
static cvar_t			*cm_noCurves;
static cvar_t			*cm_playerCurveClip;
static cvar_t			*cm_debugUpdate;

static idt3_cm_world_t	*cm_world;
static char				cm_cached_name[MAX_QPATH];
static unsigned			cm_last_checksum;

static idt3_cm_world_t *EnsureWorld( void ) {
	if ( !cm_world ) {
		cm_world = idt3_rs_cm_new();
	}
	return cm_world;
}

// idtech3-wasm: snapshot selection (sv_snapshot.c) asks rust/server, which reads this world
idt3_cm_world_t *CM_RustWorld( void ) {
	return EnsureWorld();
}

static void AddEffort( const idt3_cm_effort_t *eff ) {
	c_traces += (int)eff->traces;
	c_brush_traces += (int)eff->brush_traces;
	c_patch_traces += (int)eff->patch_traces;
	c_pointcontents += (int)eff->point_lookups;
}

static void RaiseHandleError( const idt3_cm_error_t *err ) {
	switch ( err->code ) {
	case IDT3_CM_ERR_BAD_HANDLE_NEG:
		Com_Error( ERR_DROP, "CM_ClipHandleToModel: bad handle %i", err->a );
		break;
	case IDT3_CM_ERR_BAD_HANDLE_RANGE:
		Com_Error( ERR_DROP, "CM_ClipHandleToModel: bad handle %i < %i < %i",
			err->a, err->b, err->c );
		break;
	case IDT3_CM_ERR_BAD_HANDLE_HIGH:
		Com_Error( ERR_DROP, "CM_ClipHandleToModel: bad handle %i", err->a );
		break;
	default:
		Com_Error( ERR_DROP, "CM_ClipHandleToModel: bad handle" );
		break;
	}
}

static void RaiseLoadError( const char *name, const idt3_cm_error_t *err ) {
	switch ( err->code ) {
	case IDT3_CM_ERR_VERSION:
		Com_Error( ERR_DROP, "CM_LoadMap: %s has wrong version number (%i should be %i)",
			name, err->a, BSP_VERSION );
		break;
	case IDT3_CM_ERR_FUNNY_SHADERS:
		Com_Error( ERR_DROP, "CMod_LoadShaders: funny lump size" );
		break;
	case IDT3_CM_ERR_FUNNY_SUBMODELS:
		Com_Error( ERR_DROP, "CMod_LoadSubmodels: funny lump size" );
		break;
	case IDT3_CM_ERR_FUNNY_LUMP:
		Com_Error( ERR_DROP, "MOD_LoadBmodel: funny lump size" );
		break;
	case IDT3_CM_ERR_NO_SHADERS:
		Com_Error( ERR_DROP, "Map with no shaders" );
		break;
	case IDT3_CM_ERR_NO_LEAFS:
		Com_Error( ERR_DROP, "Map with no leafs" );
		break;
	case IDT3_CM_ERR_NO_PLANES:
		Com_Error( ERR_DROP, "Map with no planes" );
		break;
	case IDT3_CM_ERR_NO_MODELS:
		Com_Error( ERR_DROP, "Map with no models" );
		break;
	case IDT3_CM_ERR_NO_NODES:
		Com_Error( ERR_DROP, "Map has no nodes" );
		break;
	case IDT3_CM_ERR_MAX_SUBMODELS:
		Com_Error( ERR_DROP, "MAX_SUBMODELS exceeded" );
		break;
	case IDT3_CM_ERR_BAD_BRUSHSIDE_SHADER:
		Com_Error( ERR_DROP, "CMod_LoadBrushSides: bad shaderNum: %i", err->a );
		break;
	case IDT3_CM_ERR_BAD_BRUSH_SHADER:
		Com_Error( ERR_DROP, "CMod_LoadBrushes: bad shaderNum: %i", err->a );
		break;
	case IDT3_CM_ERR_MAX_PATCH_VERTS:
		Com_Error( ERR_DROP, "ParseMesh: MAX_PATCH_VERTS" );
		break;
	case IDT3_CM_ERR_PATCH_BAD_PARAMS:
		Com_Error( ERR_DROP, "CM_GeneratePatchFacets: bad parameters: (%i, %i, %p)",
			err->a, err->b, (void *)0 );
		break;
	case IDT3_CM_ERR_PATCH_EVEN:
		Com_Error( ERR_DROP, "CM_GeneratePatchFacets: even sizes are invalid for quadratic meshes" );
		break;
	case IDT3_CM_ERR_PATCH_GRID_SIZE:
		Com_Error( ERR_DROP, "CM_GeneratePatchFacets: source is > MAX_GRID_SIZE" );
		break;
	case IDT3_CM_ERR_MAX_PATCH_PLANES:
		Com_Error( ERR_DROP, "MAX_PATCH_PLANES" );
		break;
	case IDT3_CM_ERR_MAX_FACETS:
		Com_Error( ERR_DROP, "MAX_FACETS" );
		break;
	case IDT3_CM_ERR_CUTOFF:
	case IDT3_CM_ERR_BAD_REF:
	default:
		Com_Error( ERR_DROP, "CM_LoadMap: %s is corrupt or truncated", name );
		break;
	}
}

static idt3_cm_rules_t CurrentRules( void ) {
	idt3_cm_rules_t rules;
	if ( !cm_debugUpdate ) {
		cm_debugUpdate = Cvar_Get( "r_debugSurfaceUpdate", "1", 0 );
	}
	rules.no_curves = cm_noCurves ? cm_noCurves->integer : 0;
	rules.point_curve_clip = cm_playerCurveClip ? cm_playerCurveClip->integer : 1;
	rules.record_debug = cm_debugUpdate ? cm_debugUpdate->integer : 1;
	return rules;
}

static void BuildRotationMatrix( const vec3_t angles, float matrix[9] ) {
	vec3_t forward, right, up;
	AngleVectors( angles, forward, right, up );
	VectorInverse( right );
	matrix[0] = forward[0]; matrix[1] = forward[1]; matrix[2] = forward[2];
	matrix[3] = right[0];   matrix[4] = right[1];   matrix[5] = right[2];
	matrix[6] = up[0];      matrix[7] = up[1];      matrix[8] = up[2];
}

// idtech3-wasm: entity clipping (sv_world.c) runs its sweeps in rust/server
// with the rules of the moment, then hands back the work done and any error.
void CM_RustRules( idt3_cm_rules_t *rules ) {
	*rules = CurrentRules();
}

void CM_RustSettle( const idt3_cm_effort_t *effort, const idt3_cm_error_t *error ) {
	AddEffort( effort );
	if ( error->code == IDT3_CM_ERR_BAD_INDEX ) {
		Com_Error( ERR_DROP, "CM_InlineModel: bad number" );
	} else if ( error->code != IDT3_CM_ERR_OK ) {
		RaiseHandleError( error );
	}
}

void CM_LoadMap( const char *name, qboolean clientload, int *checksum ) {
	union {
		int		*i;
		void	*v;
	} buf;
	int				length;
	idt3_cm_error_t	err;
	uint32_t		oddities[5];
	uint32_t		n;
	idt3_cm_world_t	*world;

	if ( !name || !name[0] ) {
		Com_Error( ERR_DROP, "CM_LoadMap: NULL name" );
	}

	cm_noAreas = Cvar_Get( "cm_noAreas", "0", CVAR_CHEAT );
	cm_noCurves = Cvar_Get( "cm_noCurves", "0", CVAR_CHEAT );
	cm_playerCurveClip = Cvar_Get( "cm_playerCurveClip", "1", CVAR_ARCHIVE | CVAR_CHEAT );
	Com_DPrintf( "CM_LoadMap( %s, %i )\n", name, clientload );

	if ( !strcmp( cm_cached_name, name ) && clientload ) {
		*checksum = cm_last_checksum;
		return;
	}

	world = EnsureWorld();
	cm_cached_name[0] = '\0';
	idt3_rs_cm_clear( world );

	length = FS_ReadFile( name, &buf.v );
	if ( !buf.i ) {
		Com_Error( ERR_DROP, "Couldn't load %s", name );
	}

	// idtech3-wasm: rust/vfs answers the map's checksum (Com_BlockChecksum, md4.c)
	cm_last_checksum = LittleLong( idt3_rs_block_checksum( buf.v, length ) );
	*checksum = cm_last_checksum;

	Com_Memset( oddities, 0, sizeof( oddities ) );
	if ( !idt3_rs_cm_load( world, (const byte *)buf.v, (size_t)length, &err, oddities ) ) {
		FS_FreeFile( buf.v );
		RaiseLoadError( name, &err );
	}

	FS_FreeFile( buf.v );

	for ( n = 0; n < oddities[0]; n++ ) {
		Com_Printf( "WARNING: CM_GridPlane unresolvable\n" );
	}
	for ( n = 0; n < oddities[1]; n++ ) {
		Com_DPrintf( "WARNING: CM_SetBorderInward: mixed plane sides\n" );
	}
	for ( n = 0; n < oddities[2]; n++ ) {
		Com_Printf( "ERROR: too many bevels\n" );
	}
	for ( n = 0; n < oddities[3]; n++ ) {
		Com_Printf( "WARNING: bevel plane already used\n" );
	}
	for ( n = 0; n < oddities[4]; n++ ) {
		Com_DPrintf( "WARNING: CM_AddFacetBevels... invalid bevel\n" );
	}

	if ( !clientload ) {
		Q_strncpyz( cm_cached_name, name, sizeof( cm_cached_name ) );
	}
}

void CM_ClearMap( void ) {
	cm_cached_name[0] = '\0';
	idt3_rs_cm_clear( EnsureWorld() );
}

clipHandle_t CM_InlineModel( int index ) {
	idt3_cm_error_t err;
	int handle = idt3_rs_cm_inline_model( EnsureWorld(), index, &err );
	if ( err.code != IDT3_CM_ERR_OK ) {
		Com_Error( ERR_DROP, "CM_InlineModel: bad number" );
	}
	return handle;
}

clipHandle_t CM_TempBoxModel( const vec3_t mins, const vec3_t maxs, int capsule ) {
	return idt3_rs_cm_temp_box( EnsureWorld(), mins, maxs, capsule );
}

#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
void CM_ModelBounds( clipHandle_t model, vec3_t mins, vec3_t maxs ) {
	idt3_cm_error_t err;
	if ( !idt3_rs_cm_model_bounds( EnsureWorld(), model, mins, maxs, &err ) ) {
		RaiseHandleError( &err );
	}
}
#endif


int CM_NumClusters( void ) {
	int clusters = 0;
	idt3_rs_cm_counts( EnsureWorld(), &clusters, NULL, NULL );
	return clusters;
}

int CM_NumInlineModels( void ) {
	int submodels = 0;
	idt3_rs_cm_counts( EnsureWorld(), NULL, &submodels, NULL );
	return submodels;
}

char *CM_EntityString( void ) {
	return (char *)idt3_rs_cm_entity_string( EnsureWorld() );
}

byte *CM_ClusterPVS( int cluster ) {
	return (byte *)idt3_rs_cm_cluster_pvs( EnsureWorld(), cluster );
}

// idtech3-wasm: cgame's trap_R_inPVS, answered here instead of by the renderer
// (R_inPVS read these rows anyway). Same tree as the renderer's world.
qboolean CM_InViewPVS( const vec3_t eye, const vec3_t target ) {
	int sees = idt3_rs_cm_sees( EnsureWorld(), eye, target );

	if ( sees < 0 ) {
		Com_Error( ERR_DROP, "R_PointInLeaf: bad model" );
	}
	return sees ? qtrue : qfalse;
}

#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
int CM_PointLeafnum( const vec3_t p ) {
	idt3_cm_effort_t eff;
	int leaf = idt3_rs_cm_point_leaf( EnsureWorld(), p, &eff );
	AddEffort( &eff );
	return leaf;
}
#endif


#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
int CM_BoxLeafnums( const vec3_t mins, const vec3_t maxs, int *list, int listsize, int *lastLeaf ) {
	return idt3_rs_cm_box_leafnums( EnsureWorld(), mins, maxs, list, listsize, lastLeaf );
}
#endif


#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
int CM_LeafCluster( int leafnum ) {
	idt3_cm_error_t err;
	int cluster = idt3_rs_cm_leaf_info( EnsureWorld(), leafnum, 0, &err );
	if ( err.code != IDT3_CM_ERR_OK ) {
		Com_Error( ERR_DROP, "CM_LeafCluster: bad number" );
	}
	return cluster;
}
#endif


#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
int CM_LeafArea( int leafnum ) {
	idt3_cm_error_t err;
	int area = idt3_rs_cm_leaf_info( EnsureWorld(), leafnum, 1, &err );
	if ( err.code != IDT3_CM_ERR_OK ) {
		Com_Error( ERR_DROP, "CM_LeafArea: bad number" );
	}
	return area;
}
#endif


int CM_PointContents( const vec3_t p, clipHandle_t model ) {
	idt3_cm_effort_t eff;
	idt3_cm_error_t err;
	int contents = idt3_rs_cm_point_contents( EnsureWorld(), p, model, NULL, NULL, &eff, &err );
	if ( err.code != IDT3_CM_ERR_OK ) {
		RaiseHandleError( &err );
	}
	AddEffort( &eff );
	return contents;
}

int CM_TransformedPointContents( const vec3_t p, clipHandle_t model, const vec3_t origin, const vec3_t angles ) {
	idt3_cm_effort_t eff;
	idt3_cm_error_t err;
	float matrix[9];
	const float *axes = NULL;
	int contents;

	if ( angles[0] || angles[1] || angles[2] ) {
		BuildRotationMatrix( angles, matrix );
		axes = matrix;
	}
	contents = idt3_rs_cm_point_contents( EnsureWorld(), p, model, origin, axes, &eff, &err );
	if ( err.code != IDT3_CM_ERR_OK ) {
		RaiseHandleError( &err );
	}
	AddEffort( &eff );
	return contents;
}

void CM_BoxTrace( trace_t *results, const vec3_t start, const vec3_t end,
				  vec3_t mins, vec3_t maxs,
				  clipHandle_t model, int brushmask, int capsule ) {
	idt3_cm_rules_t rules = CurrentRules();
	idt3_cm_effort_t eff;
	idt3_cm_error_t err;

	if ( !idt3_rs_cm_trace( EnsureWorld(), start, end, mins, maxs, model, brushmask, capsule,
			NULL, NULL, 0, &rules, results, &eff, &err ) ) {
		RaiseHandleError( &err );
	}
	AddEffort( &eff );
}

void CM_TransformedBoxTrace( trace_t *results, const vec3_t start, const vec3_t end,
							 vec3_t mins, vec3_t maxs,
							 clipHandle_t model, int brushmask,
							 const vec3_t origin, const vec3_t angles, int capsule ) {
	idt3_cm_rules_t rules = CurrentRules();
	idt3_cm_effort_t eff;
	idt3_cm_error_t err;
	float matrix[9];
	const float *axes = NULL;

	if ( angles[0] || angles[1] || angles[2] ) {
		BuildRotationMatrix( angles, matrix );
		axes = matrix;
	}
	if ( !idt3_rs_cm_trace( EnsureWorld(), start, end, mins, maxs, model, brushmask, capsule,
			origin, axes, 1, &rules, results, &eff, &err ) ) {
		RaiseHandleError( &err );
	}
	AddEffort( &eff );
}

#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
void CM_AdjustAreaPortalState( int area1, int area2, qboolean open ) {
	idt3_cm_error_t err;
	if ( !idt3_rs_cm_adjust_area_portal( EnsureWorld(), area1, area2, open, &err ) ) {
		if ( err.code == IDT3_CM_ERR_AREA_NEG_REF ) {
			Com_Error( ERR_DROP, "CM_AdjustAreaPortalState: negative reference count" );
		}
		Com_Error( ERR_DROP, "CM_ChangeAreaPortalState: bad area number" );
	}
}
#endif


#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
qboolean CM_AreasConnected( int area1, int area2 ) {
	idt3_cm_error_t err;
	int no_areas = cm_noAreas ? cm_noAreas->integer : 0;
	int res = idt3_rs_cm_areas_connected( EnsureWorld(), area1, area2, no_areas, &err );
	if ( res < 0 ) {
		Com_Error( ERR_DROP, "area >= cm.numAreas" );
	}
	return res ? qtrue : qfalse;
}
#endif


#ifdef IDT3_CM_CHECK_ONLY /* M7.3: unlinked in product, collision check only */
int CM_WriteAreaBits( byte *buffer, int area ) {
	int no_areas = cm_noAreas ? cm_noAreas->integer : 0;
	return idt3_rs_cm_write_area_bits( EnsureWorld(), buffer, area, no_areas );
}
#endif


void BotDrawDebugPolygons( void (*drawPoly)(int color, int numPoints, float *points), int value );

void CM_DrawDebugSurface( void (*drawPoly)(int color, int numPoints, float *points) ) {
	static cvar_t	*cv;
	static cvar_t	*cv2;
	int				count, chopped = 0, i;
	idt3_cm_world_t	*world;

	if ( !cv2 ) {
		cv2 = Cvar_Get( "r_debugSurface", "0", 0 );
	}
	if ( cv2->integer != 1 ) {
		BotDrawDebugPolygons( drawPoly, cv2->integer );
		return;
	}
	if ( !cv ) {
		cv = Cvar_Get( "cm_debugSize", "2", 0 );
	}

	world = EnsureWorld();
	count = idt3_rs_cm_debug_surface_build( world, cv->value, &chopped );
	if ( count < 0 ) {
		return;
	}
	for ( i = 0; i < chopped; i++ ) {
		Com_Printf( "winding chopped away by border planes\n" );
	}
	for ( i = 0; i < count; i++ ) {
		idt3_cm_debug_poly_t poly;
		if ( idt3_rs_cm_debug_surface_poly( world, i, &poly ) ) {
			drawPoly( poly.color, poly.num_points, (float *)poly.points );
		}
	}
}
