/*
 * Asks the renderer which surfaces of a map many views draw, and prints one
 * line per view: what went to the draw list (surface, sort key, cubemap), the
 * light and shadow bits left on the surfaces, the visible bounds, the counters,
 * the lights no seen leaf reaches, which surfaces brush models will skip, and
 * the r_showcluster lines. Linked once with tr_world.c's own code
 * (IDT3_C_WORLD) and once with tr_world_rust.c and rust/render; the lines have
 * to be equal.
 *
 * usage: driver FAULT VIEWS MAP...
 * Views come in runs that go back to earlier places, so the five remembered
 * cluster sets are hit, missed, replaced and thrown away (area mask changed,
 * r_showcluster changed), with r_lockpvs, r_nocull, r_nocurves,
 * r_facePlaneCull, shadow and orthographic views, far planes, up to more than
 * MAX_DLIGHTS lights and more than MAX_DRAWN_PSHADOWS player shadows.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_bsp.c"

extern trGlobals_t	tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
extern refimport_t	ri;
backEndState_t	backEnd;
int				hostFault;
shaderCommands_t	tess;
void			( *rb_surfaceTable[SF_NUM_SURFACE_TYPES] )( void * );
int				qglesMajorVersion = 3;

static cvar_t	zero, one = { .integer = 1, .value = 1 }, subdivisions = { .value = 4 }, bright;
static cvar_t	drawworld, nocull, nocurves, facePlaneCull, lockpvs, showcluster;
cvar_t	*r_cubeMapping = &zero, *r_cubemapSize = &zero, *r_fullbright = &zero, *r_hdr = &zero,
		*r_lightmap = &zero, *r_mapOverBrightBits = &bright, *r_mergeLightmaps = &zero,
		*r_singleShader = &zero, *r_vertexLight = &zero, *r_subdivisions = &subdivisions,
		*r_ambientScale = &zero, *r_directedScale = &zero, *r_debugLight = &zero,
		*r_drawworld = &drawworld, *r_nocull = &nocull, *r_nocurves = &nocurves,
		*r_facePlaneCull = &facePlaneCull, *r_lockpvs = &lockpvs, *r_showcluster = &showcluster,
		*r_norefresh = &zero, *r_drawentities = &one, *r_portalOnly = &zero, *r_shadows = &zero,
		*r_znear = &one, *r_zproj = &one, *r_stereoSeparation = &zero, *r_debugSurface = &zero,
		*r_forceSun = &zero, *r_sunlightMode = &zero, *r_dlightMode = &zero, *r_pshadowDist = &zero,
		*r_shadowCascadeZFar = &zero, *r_shadowCascadeZNear = &zero, *r_shadowCascadeZBias = &zero,
		*r_shadowMapSize = &zero, *r_drawSun = &zero, *r_ignore = &zero, *r_flares = &zero, *r_fastsky = &zero, *r_noportals = &zero;

static const char	*mapPath;

void R_SetupFrustum( viewParms_t *dest, float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep );

// ------------------------------------------------ what tr_bsp.c calls

void R_LoadMarkSurfaces( const void *map, long length ) {}
void R_BindNullVao( void ) {}
void R_VaoPackTangent( int16_t *out, vec4_t v ) {}
model_t *R_AllocModel( void ) { return calloc( sizeof( model_t ), 1 ); }
void R_VaoPackColor( uint16_t *out, vec4_t c ) {}
void R_VaoPackNormal( int16_t *out, vec3_t v ) {
	for ( int i = 0; i < 3; i++ ) out[i] = (int)( v[i] * 32767 );
}
void R_VaoUnpackNormal( vec3_t v, int16_t *pack ) { VectorScale( pack, 1 / 32767.0f, v ); }
int R_LightDirForPoint( vec3_t point, vec3_t lightDir, vec3_t normal, world_t *world ) { return qfalse; }

// A few materials, so faces are front, back and two sided and sort apart
#define MATERIALS	7
static shader_t	materials[MATERIALS];

shader_t *R_FindShaderEx( const char *name, int lightmap, qboolean mip, int real ) {
	unsigned	h = 5381;

	for ( const char *c = name; *c; c++ ) h = h * 33 + (unsigned char)*c;
	return &materials[h % MATERIALS];
}
shader_t *R_FindShader( const char *name, int lightmap, qboolean mip ) { return R_FindShaderEx( name, lightmap, mip, 0 ); }
void R_RemapShader( const char *from, const char *to, const char *offset ) {}

// ------------------------------------------------ host

static char	notes[4096];

static void QDECL Printf( int level, const char *format, ... ) {
	char	text[1024];
	va_list	arguments;

	va_start( arguments, format );
	vsnprintf( text, sizeof( text ), format, arguments );
	va_end( arguments );
	if ( strstr( text, "cluster:" ) && strlen( notes ) + strlen( text ) < sizeof( notes ) - 1 ) {
		strcat( notes, text );
	}
}
static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	printf( "error %s\n", format );
	exit( 1 );
}
static void *Alloc( int size ) { return calloc( size + 16, 1 ); }
static void *TempAlloc( int size ) { return calloc( size + 16, 1 ); }
static void TempFree( void *p ) { free( p ); }
static void *HunkAlloc( int size, ha_pref preference ) { return calloc( size + 16, 1 ); }

static long ReadFile( const char *name, void **buffer ) {
	FILE	*f;
	long	length;

	f = fopen( mapPath, "rb" );
	if ( !f ) {
		*buffer = NULL;
		return -1;
	}
	fseek( f, 0, SEEK_END );
	length = ftell( f );
	rewind( f );
	*buffer = calloc( length + 16, 1 );
	fread( *buffer, 1, length, f );
	fclose( f );
	( (dheader_t *)*buffer )->lumps[LUMP_LIGHTMAPS].filelen = 0;	// textures
	return length;
}
static void KeepFile( void *file ) {}

// ------------------------------------------------ random numbers

static uint32_t state;

static uint32_t Random( uint32_t below ) {
	state ^= state << 13;
	state ^= state >> 17;
	state ^= state << 5;
	return ( state >> 4 ) % below;
}
static float Between( float low, float high ) { return low + ( high - low ) * ( Random( 1 << 20 ) / 1048576.0f ); }

static void Direction( vec3_t out ) {
	do {
		for ( int i = 0; i < 3; i++ ) out[i] = Between( -1, 1 );
	} while ( !VectorNormalize( out ) );
}

static void Plane( cplane_t *plane, const vec3_t through ) {
	Direction( plane->normal );
	plane->dist = DotProduct( through, plane->normal );
	plane->type = PLANE_NON_AXIAL;
	SetPlaneSignbits( plane );
}

// ------------------------------------------------ answers

static uint64_t hash;

static void Mix( const void *data, int words ) {
	for ( int i = 0; i < words; i++ ) {
		hash = ( hash ^ ( (const uint32_t *)data )[i] ) * 1099511628211ull;
	}
}

typedef struct {
	const void	*data;
	int			surface;
} owner_t;

static owner_t	*owners;

static int ByData( const void *a, const void *b ) {
	const char *x = ( (const owner_t *)a )->data, *y = ( (const owner_t *)b )->data;

	return x < y ? -1 : x > y;
}

static int SurfaceOf( const void *data ) {
	const owner_t	key = { data, 0 };
	const owner_t	*found = bsearch( &key, owners, s_worldData.numsurfaces, sizeof( *owners ), ByData );

	return found ? found->surface : -1;
}

// What R_AddBrushModelSurfaces calls besides the surfaces
static model_t	doorModel;
static bmodel_t	doorBounds;
model_t *R_GetModelByHandle( qhandle_t index ) { return &doorModel; }
void R_SetupEntityLighting( const trRefdef_t *refdef, trRefEntity_t *ent ) {}
void R_DlightBmodel( bmodel_t *bmodel ) {}

// ------------------------------------------------ views

#define PLACES	8

static vec3_t	places[PLACES];
static drawSurf_t	drawn[MAX_DRAWSURFS];
static dlight_t		lamps[MAX_DLIGHTS + 4];
static pshadow_t	shadows[MAX_CALC_PSHADOWS];

// Inside a leaf of the map mostly, sometimes anywhere around it
static void Somewhere( vec3_t point ) {
	const world_t	*w = &s_worldData;
	const mnode_t	*leaf = &w->nodes[w->numDecisionNodes + Random( w->numnodes - w->numDecisionNodes )];

	for ( int i = 0; i < 3; i++ ) {
		if ( Random( 10 ) && leaf->cluster >= 0 ) point[i] = Between( leaf->mins[i], leaf->maxs[i] );
		else point[i] = Between( w->nodes[0].mins[i] - 500, w->nodes[0].maxs[i] + 500 );
	}
}

static void View( int number ) {
	viewParms_t	*v = &tr.viewParms;
	vec3_t		origin, *place;
	float		fov;
	int			mode;

	// where: a remembered place half of the time, so the five sets come back
	place = &places[Random( PLACES )];
	if ( Random( 2 ) ) Somewhere( *place );
	VectorCopy( *place, origin );

	memset( v, 0, sizeof( *v ) );
	VectorCopy( origin, v->or.origin );
	VectorCopy( origin, v->or.viewOrigin );
	Direction( v->or.axis[0] );
	PerpendicularVector( v->or.axis[2], v->or.axis[0] );
	CrossProduct( v->or.axis[2], v->or.axis[0], v->or.axis[1] );
	VectorCopy( origin, v->pvsOrigin );
	if ( Random( 8 ) == 0 ) Somewhere( v->pvsOrigin );		// through a portal

	mode = Random( 10 );
	if ( mode == 0 ) v->flags |= VPF_DEPTHSHADOW;
	if ( mode == 1 ) v->flags |= VPF_SHADOWMAP;
	if ( mode == 2 ) v->flags |= VPF_DEPTHSHADOW | VPF_SHADOWMAP;
	if ( Random( 8 ) == 0 ) {		// box shaped, as the sun's
		const float side = Between( 64, 2048 );

		v->flags |= VPF_ORTHOGRAPHIC;
		for ( int i = 0; i < 4; i++ ) {
			const float sign = i & 1 ? -1 : 1;

			VectorScale( v->or.axis[1 + i / 2], sign, v->frustum[i].normal );
			v->frustum[i].dist = DotProduct( origin, v->frustum[i].normal ) - side;
			v->frustum[i].type = PLANE_NON_AXIAL;
			SetPlaneSignbits( &v->frustum[i] );
		}
		VectorScale( v->or.axis[0], -1, v->frustum[4].normal );
		v->frustum[4].dist = DotProduct( origin, v->frustum[4].normal ) - Between( 100, 8000 );
		v->frustum[4].type = PLANE_NON_AXIAL;
		SetPlaneSignbits( &v->frustum[4] );
		if ( Random( 2 ) ) v->flags |= VPF_FARPLANEFRUSTUM;
	} else {
		fov = Between( 30, 150 );
		R_SetupFrustum( v, -4 * tan( DEG2RAD( fov / 2 ) ), 4 * tan( DEG2RAD( fov / 2 ) ),
			4 * tan( DEG2RAD( fov * 0.75f / 2 ) ), 4, Random( 3 ) ? Between( 200, 6000 ) : 0,
			Random( 20 ) == 0 ? Between( -8, 8 ) : 0 );
	}
	tr.or = v->or;
	tr.viewCount++;

	// what the scene holds
	if ( Random( 6 ) == 0 ) {
		for ( int i = 0; i < MAX_MAP_AREA_BYTES; i++ ) tr.refdef.areamask[i] = Random( 3 ) ? 0 : Random( 256 );
		tr.refdef.areamaskModified = qtrue;
	} else {
		tr.refdef.areamaskModified = Random( 20 ) == 0;
	}
	tr.refdef.rdflags = Random( 40 ) == 0 ? RDF_NOWORLDMODEL : 0;
	tr.refdef.dlights = lamps;
	tr.refdef.num_dlights = Random( 3 ) ? Random( 5 ) : Random( MAX_DLIGHTS + 4 );
	for ( int i = 0; i < tr.refdef.num_dlights; i++ ) {
		const float reach = Random( 4 ) ? Between( 0, 600 ) : Between( 0, 4000 );

		for ( int j = 0; j < 3; j++ ) lamps[i].origin[j] = origin[j] + Between( -reach, reach );
		lamps[i].radius = Random( 10 ) ? Between( 10, 400 ) : 0;
	}
	tr.refdef.pshadows = shadows;
	tr.refdef.num_pshadows = Random( 3 ) ? Random( 4 ) : Random( MAX_DRAWN_PSHADOWS + 4 );
	for ( int i = 0; i < tr.refdef.num_pshadows; i++ ) {
		pshadow_t	*s = &shadows[i];

		for ( int j = 0; j < 3; j++ ) s->viewOrigin[j] = origin[j] + Between( -500, 500 );
		s->viewRadius = Between( 5, 80 );
		VectorCopy( s->viewOrigin, s->lightOrigin );
		s->lightOrigin[2] += Between( 0, 300 );
		s->lightRadius = Between( 50, 900 );
		Plane( &s->cullPlane, s->viewOrigin );
	}

	drawworld.integer = Random( 30 ) != 0;
	nocull.integer = Random( 15 ) == 0;
	nocurves.integer = Random( 10 ) == 0;
	facePlaneCull.integer = Random( 5 ) != 0;
	if ( Random( 12 ) == 0 ) lockpvs.integer ^= 1;
	if ( Random( 10 ) == 0 ) {
		showcluster.integer ^= 1;
		showcluster.modified = qtrue;
	}

	// ask
	tr.refdef.drawSurfs = drawn;
	tr.refdef.numDrawSurfs = 0;
	tr.refdef.dlightMask = 0x5a5a5a5a;
	memset( &tr.pc, 0, sizeof( tr.pc ) );
	VectorSet( v->visBounds[0], 12345, 12345, 12345 );
	VectorSet( v->visBounds[1], -12345, -12345, -12345 );
	notes[0] = 0;
	tr.currentEntityNum = 77;
	R_AddWorldSurfaces();

	// answer
	hash = 14695981039346656037ull;
	for ( int i = 0; i < tr.refdef.numDrawSurfs; i++ ) {
		const int			surface = SurfaceOf( drawn[i].surface );
		const msurface_t	*s = &s_worldData.surfaces[surface];
		int					bits[2] = { 0, 0 };

		switch ( *s->data ) {
		case SF_FACE:
		case SF_GRID:
		case SF_TRIANGLES:
			bits[0] = ( (srfBspSurface_t *)s->data )->dlightBits;
			bits[1] = ( (srfBspSurface_t *)s->data )->pshadowBits;
			break;
		default:
			break;
		}
		Mix( &surface, 1 );
		Mix( &drawn[i].sort, 1 );
		Mix( &drawn[i].cubemapIndex, 1 );
		Mix( bits, 2 );
	}
	printf( "view %d world %d flags %x lamps %d shades %d drawn %d %016llx",
		number, drawworld.integer, v->flags, tr.refdef.num_dlights, tr.refdef.num_pshadows,
		tr.refdef.numDrawSurfs, (unsigned long long)hash );

	hash = 14695981039346656037ull;
	for ( int i = s_worldData.numWorldSurfaces; i < s_worldData.numsurfaces; i++ ) {
		if ( s_worldData.surfacesViewCount[i] == tr.viewCount ) Mix( &i, 1 );
	}
	printf( " beyond %016llx", (unsigned long long)hash );

	// a door or platform: some of the surfaces past the map's own, placed
	// anywhere, seen from where the view is
	if ( s_worldData.numsurfaces > s_worldData.numWorldSurfaces && drawworld.integer && Random( 4 ) ) {
		static trRefEntity_t	ent;
		const int				extra = s_worldData.numsurfaces - s_worldData.numWorldSurfaces;
		const int				before = tr.refdef.numDrawSurfs;
		orientationr_t			saved = tr.or;
		vec3_t					delta;
		int						glowing = tr.pc.c_dlightSurfaces, dark = tr.pc.c_dlightSurfacesCulled;

		// RE_AddDynamicLightToScene never goes past MAX_DLIGHTS; beyond it C shifts 1 by 32 or more
		if ( tr.refdef.num_dlights > MAX_DLIGHTS ) tr.refdef.num_dlights = MAX_DLIGHTS;
		doorModel.bmodel = &doorBounds;
		doorBounds.firstSurface = s_worldData.numWorldSurfaces + Random( extra );
		doorBounds.numSurfaces = 1 + Random( s_worldData.numsurfaces - doorBounds.firstSurface );
		for ( int i = 0; i < 3; i++ ) {
			doorBounds.bounds[0][i] = Between( -3000, 3000 );
			doorBounds.bounds[1][i] = doorBounds.bounds[0][i] + Between( 0, 3000 );
		}
		if ( Random( 2 ) ) {
			for ( int i = 0; i < 3; i++ ) {
				doorBounds.bounds[0][i] = -100000;
				doorBounds.bounds[1][i] = 100000;
			}
		}
		Somewhere( tr.or.origin );
		Direction( tr.or.axis[0] );
		PerpendicularVector( tr.or.axis[2], tr.or.axis[0] );
		CrossProduct( tr.or.axis[2], tr.or.axis[0], tr.or.axis[1] );
		if ( !Random( 3 ) ) AxisClear( tr.or.axis );
		if ( Random( 2 ) ) {		// where the map has it: in reach of what it was made for
			AxisClear( tr.or.axis );
			for ( int i = 0; i < 3; i++ ) tr.or.origin[i] = Between( -60, 60 );
		}
		VectorSubtract( v->or.viewOrigin, tr.or.origin, delta );
		for ( int i = 0; i < 3; i++ ) tr.or.viewOrigin[i] = DotProduct( delta, tr.or.axis[i] );
		ent.needDlights = Random( 4 ) != 0 && tr.refdef.num_dlights > 0;
		tr.currentEntity = &ent;
		tr.currentEntityNum = 5;
		tr.refdef.pshadows = shadows;
		for ( int i = doorBounds.firstSurface; i < doorBounds.firstSurface + doorBounds.numSurfaces; i++ ) {
			// as R_DlightBmodel and earlier views left them
			if ( Random( 2 ) ) s_worldData.surfacesViewCount[i] = tr.viewCount;
		}
		if ( Random( 2 ) && tr.refdef.num_dlights ) {
			const msurface_t *any = &s_worldData.surfaces[doorBounds.firstSurface];

			VectorCopy( any->cullinfo.type & CULLINFO_SPHERE ? any->cullinfo.localOrigin : any->cullinfo.bounds[0], lamps[0].origin );
			VectorAdd( lamps[0].origin, tr.or.origin, lamps[0].origin );
			lamps[0].radius = Between( 50, 600 );
		}
		R_AddBrushModelSurfaces( &ent );
		tr.or = saved;

		hash = 14695981039346656037ull;
		for ( int i = before; i < tr.refdef.numDrawSurfs; i++ ) {
			const int			surface = SurfaceOf( drawn[i].surface );
			const msurface_t	*s = &s_worldData.surfaces[surface];
			int					bits[2] = { 0, 0 };

			switch ( *s->data ) {
			case SF_FACE:
			case SF_GRID:
			case SF_TRIANGLES:
				bits[0] = ( (srfBspSurface_t *)s->data )->dlightBits;
				bits[1] = ( (srfBspSurface_t *)s->data )->pshadowBits;
				break;
			default:
				break;
			}
			Mix( &surface, 1 );
			Mix( &drawn[i].sort, 1 );
			Mix( &drawn[i].cubemapIndex, 1 );
			Mix( bits, 2 );
		}
		printf( " door %d+%d lit %d drawn %d %016llx glowing %d dark %d", doorBounds.firstSurface,
			doorBounds.numSurfaces, ent.needDlights, tr.refdef.numDrawSurfs - before,
			(unsigned long long)hash, tr.pc.c_dlightSurfaces - glowing, tr.pc.c_dlightSurfacesCulled - dark );
		hash = 14695981039346656037ull;
		for ( int i = s_worldData.numWorldSurfaces; i < s_worldData.numsurfaces; i++ ) {
			if ( s_worldData.surfacesViewCount[i] == tr.viewCount ) Mix( &i, 1 );
		}
		printf( " stamped %016llx", (unsigned long long)hash );
	}
	hash = 14695981039346656037ull;
	Mix( v->visBounds, 6 );
	printf( " bounds %016llx leaves %d glowing %d dark %d mask %08x entity %d showcluster %d %d\n",
		(unsigned long long)hash, tr.pc.c_leafs, tr.pc.c_dlightSurfaces, tr.pc.c_dlightSurfacesCulled,
		tr.refdef.dlightMask, tr.currentEntityNum, showcluster.integer, showcluster.modified );
	if ( notes[0] ) printf( "%s", notes );
}

// ------------------------------------------------ maps

static void Map( const char *path, int views ) {
	mapPath = path;
	tr.worldMapLoaded = qfalse;
	bright.integer = 1;
	RE_LoadWorldMap( "maps/test.bsp" );

	// No leaf of the pack's maps lists a door's or platform's surface; make
	// some do, so what brush models skip in the same view is compared too
	if ( s_worldData.numsurfaces > s_worldData.numWorldSurfaces ) {
		const int extra = s_worldData.numsurfaces - s_worldData.numWorldSurfaces;

		for ( int i = 0; i < s_worldData.nummarksurfaces; i += 37 ) {
			s_worldData.marksurfaces[i] = s_worldData.numWorldSurfaces + i % extra;
		}
	}

	owners = calloc( s_worldData.numsurfaces + 1, sizeof( *owners ) );
	for ( int i = 0; i < s_worldData.numsurfaces; i++ ) {
		owners[i].data = s_worldData.surfaces[i].data;
		owners[i].surface = i;
	}
	qsort( owners, s_worldData.numsurfaces, sizeof( *owners ), ByData );

	// as RE_BeginRegistration does for each map: R_Init clears all of tr
	memset( tr.visCounts, 0, sizeof( tr.visCounts ) );
	tr.visIndex = 0;
	for ( int i = 0; i < MAX_VISCOUNTS; i++ ) tr.visClusters[i] = -2;
	for ( int i = 0; i < PLACES; i++ ) Somewhere( places[i] );

	printf( "map %s: %d surfaces (%d of the world), %d nodes, %d clusters\n", path, s_worldData.numsurfaces,
		s_worldData.numWorldSurfaces, s_worldData.numnodes, s_worldData.numClusters );
	for ( int i = 0; i < views; i++ ) View( i );
}

int main( int argc, char **argv ) {
	const int views = atoi( argv[2] );

	ri.Printf = Printf;
	ri.Error = Error;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = KeepFile;
	ri.Hunk_Alloc = HunkAlloc;
	ri.Malloc = Alloc;
	ri.Hunk_AllocateTempMemory = TempAlloc;
	ri.Hunk_FreeTempMemory = TempFree;
	ri.Free = free;
	ri.ftol = Q_ftol;
	for ( int i = 0; i < MATERIALS; i++ ) {
		materials[i].cullType = i % 3;		// front, back, two sided
		materials[i].sortedIndex = i + 1;
		materials[i].sort = SS_OPAQUE;
	}
	tr.defaultShader = &materials[0];
	for ( int i = 0; i < FUNCTABLE_SIZE; i++ ) {	// as in R_Init
		tr.sinTable[i] = sin( DEG2RAD( i * 360.0f / ( (float)( FUNCTABLE_SIZE - 1 ) ) ) );
	}

	hostFault = atoi( argv[1] );
	state = 2463534242u;
	for ( int i = 3; i < argc; i++ ) {
		Map( argv[i], views );
	}
	printf( "done\n" );
	return 0;
}
