/* Impact marks, C arm: the C code of renderergl2/tr_marks.c
   (IDT3_C_MARKS), projecting many polygons onto a map loaded
   by the renderer's own RE_LoadWorldMap. The Rust arm is
   drive.rs, calling rust/render natively with the same case
   generation.

   argv: fault map queries (fault is for the Rust arm; the
   C arm ignores it). The map is loaded as it is, and then in
   changed versions (Vary). Prints one line for each
   projection: the number of fragments and a hash of
   everything in the guest's two buffers. Then "done". */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_local.h"

#define VERSIONS	3
#define MAX_POINTS	384		// what cgame asks for
#define MAX_PIECES	128

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;
int				qglesMajorVersion = 3;

static cvar_t	zero, subdivisions = { .value = 4 }, meshes;
cvar_t	*r_cubeMapping = &zero, *r_cubemapSize = &zero, *r_fullbright = &zero, *r_hdr = &zero,
		*r_lightmap = &zero, *r_mapOverBrightBits = &zero, *r_mergeLightmaps = &zero,
		*r_singleShader = &zero, *r_vertexLight = &zero, *r_subdivisions = &subdivisions,
		*r_marksOnTriangleMeshes = &meshes;

static const char	*mapPath;
static int			version;
static dshader_t	*mapShaders;
static int			numMapShaders;

#ifdef IDT3_C_MARKS
void R_LoadMarkSurfaces( const void *map, long length ) {}
#endif

// ------------------------------------------------ what tr_bsp.c calls

void R_BindNullVao( void ) {}
model_t *R_AllocModel( void ) { return calloc( sizeof( model_t ), 1 ); }
qboolean R_CalcTangentVectors( srfVert_t *v[3] ) { return qtrue; }
void R_VaoPackColor( uint16_t *out, vec4_t c ) {}
void R_VaoPackNormal( int16_t *out, vec3_t v ) { VectorScale( v, 32767, out ); }
void R_VaoUnpackNormal( vec3_t v, int16_t *pack ) { VectorScale( pack, 1 / 32767.0f, v ); }
int R_LightDirForPoint( vec3_t point, vec3_t dir, vec3_t normal, world_t *world ) { VectorCopy( normal, dir ); return 1; }

// In the game, scripts decide what a surface is like. Here, the map does.
shader_t *R_FindShaderEx( const char *name, int lightmap, qboolean mip, int real ) {
	shader_t *shader = calloc( sizeof( *shader ), 1 );

	for ( int i = 0; i < numMapShaders; i++ ) {
		if ( !strcmp( mapShaders[i].shader, name ) ) {
			shader->surfaceFlags = mapShaders[i].surfaceFlags;
			shader->contentFlags = mapShaders[i].contentFlags;
		}
	}
	return shader;
}

shader_t *R_FindShader( const char *name, int lightmap, qboolean mip ) { return R_FindShaderEx( name, lightmap, mip, 0 ); }
void R_RemapShader( const char *from, const char *to, const char *offset ) {}

static void QDECL Printf( int level, const char *format, ... ) {}
static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	printf( "error %s\n", format );
	exit( 1 );
}
static void *Alloc( int size ) { return calloc( size + 16, 1 ); }
static void *HunkAlloc( int size, ha_pref preference ) { return calloc( size + 16, 1 ); }

// ------------------------------------------------ random numbers

static uint32_t state;

static uint32_t Random( uint32_t below ) {
	state ^= state << 13;
	state ^= state >> 17;
	state ^= state << 5;
	return ( state >> 4 ) % below;
}
static float Between( float low, float high ) { return low + ( high - low ) * ( Random( 1 << 20 ) / 1048576.0f ); }

// ------------------------------------------------ maps

#define LUMP( type, name, count, lump ) \
	type *name = (type *)( file + header->lumps[lump].fileofs ); \
	const int count = header->lumps[lump].filelen / sizeof( type )

/* Makes everything appear that a map may have: surfaces that take no marks,
   meshes, planes at odd angles, surfaces in many leaves, huge surfaces. */
static void Vary( byte *file ) {
	dheader_t	*header = (dheader_t *)file;
	LUMP( dshader_t, shaders, numShaders, LUMP_SHADERS );
	LUMP( dsurface_t, surfaces, numSurfaces, LUMP_SURFACES );
	LUMP( dplane_t, planes, numPlanes, LUMP_PLANES );
	LUMP( drawVert_t, vertices, numVertices, LUMP_DRAWVERTS );
	LUMP( int, leafSurfaces, numLeafSurfaces, LUMP_LEAFSURFACES );

	for ( int i = 0; i < numShaders; i++ ) {
		static const int flags[] = { SURF_NOMARKS, SURF_NOIMPACT, SURF_NOIMPACT | SURF_SKY };

		shaders[i].surfaceFlags = Random( 8 ) ? 0 : flags[Random( 3 )];
		shaders[i].contentFlags = Random( 12 ) ? CONTENTS_SOLID : CONTENTS_FOG;
	}
	for ( int i = 0; i < numSurfaces; i++ ) {
		dsurface_t *s = &surfaces[i];

		if ( s->surfaceType != MST_PLANAR ) continue;
		if ( Random( version == 1 ? 3 : 10 ) == 0 ) s->surfaceType = MST_TRIANGLE_SOUP;
		if ( Random( 6 ) == 0 ) {
			for ( int j = 0; j < 3; j++ ) s->lightmapVecs[2][j] += Between( -0.5f, 0.5f );
		}
		if ( version == 2 && Random( 4 ) == 0 ) {
			for ( int j = 1; j < s->numVerts; j++ ) {
				drawVert_t *first = &vertices[s->firstVert];
				vec3_t away;

				VectorSubtract( first[j].xyz, first->xyz, away );
				VectorMA( first->xyz, 100, away, first[j].xyz );
			}
		}
	}
	for ( int i = 0; i < numPlanes; i++ ) {
		if ( Random( 8 ) == 0 ) {
			for ( int j = 0; j < 3; j++ ) planes[i].normal[j] += Between( -0.2f, 0.2f );
		}
	}
	if ( version == 2 ) {
		for ( int i = 0; i < numLeafSurfaces; i++ ) {
			if ( Random( 4 ) == 0 ) leafSurfaces[i] = Random( numSurfaces );
		}
	}
}

static long ReadFile( const char *name, void **buffer ) {
	FILE		*f = fopen( mapPath, "rb" );
	dheader_t	*header;
	byte		*file;
	long		length;

	fseek( f, 0, SEEK_END );
	length = ftell( f );
	rewind( f );
	file = calloc( length + 16, 1 );
	fread( file, 1, length, f );
	fclose( f );

	header = (dheader_t *)file;
	header->lumps[LUMP_LIGHTMAPS].filelen = 0;	// textures
	if ( version ) Vary( file );
	mapShaders = (dshader_t *)( file + header->lumps[LUMP_SHADERS].fileofs );
	numMapShaders = header->lumps[LUMP_SHADERS].filelen / sizeof( dshader_t );
	*buffer = file;
	return length;
}
static void KeepFile( void *file ) {}

// ------------------------------------------------ queries

static float	points[MAX_POINTS + 80][3];
static markFragment_t	pieces[MAX_PIECES];

// -0 and 0 are the same place; C turns some of one into the other
static uint64_t Hash( uint64_t hash, const void *data, int words, qboolean floats ) {
	for ( int i = 0; i < words; i++ ) {
		uint32_t word = ( (const uint32_t *)data )[i];

		if ( floats && word == 0x80000000u ) word = 0;
		hash = ( hash ^ word ) * 1099511628211ull;
	}
	return hash;
}

// A place on a surface, and the direction it faces.
static void Aim( vec3_t at, vec3_t normal ) {
	const srfBspSurface_t	*surface;
	const glIndex_t			*corner;
	vec3_t	a, b;
	float	u, v;

	do {
		surface = (srfBspSurface_t *)tr.world->surfaces[Random( tr.world->numsurfaces )].data;
	} while ( ( surface->surfaceType != SF_FACE && surface->surfaceType != SF_GRID
		&& surface->surfaceType != SF_TRIANGLES ) || !surface->numIndexes );
	corner = surface->indexes + 3 * Random( surface->numIndexes / 3 );
	VectorSubtract( surface->verts[corner[1]].xyz, surface->verts[corner[0]].xyz, a );
	VectorSubtract( surface->verts[corner[2]].xyz, surface->verts[corner[0]].xyz, b );
	u = Between( 0, 1 );
	v = Between( 0, 1 - u );
	VectorMA( surface->verts[corner[0]].xyz, u, a, at );
	VectorMA( at, v, b, at );
	CrossProduct( b, a, normal );
	if ( surface->surfaceType == SF_FACE ) VectorCopy( surface->cullPlane.normal, normal );
	VectorNormalize( normal );
}

static void Project( int number ) {
	static const int	corners[] = { 4, 4, 4, 4, 4, 4, 4, 3, 5, 8, 1, 2, 30, 58, 59, 60, 61, 62, 64, 70 };
	static const float	paths[] = { -20, -20, -20, -20, -64, -1, -200, 0, 20 };
	const int	count = corners[Random( ARRAY_LEN( corners ) )];
	// with many corners, a small polygon loses most of them
	const float	radius = count > 50 && Random( 2 ) ? Between( 500, 4000 )
		: Random( 12 ) ? Between( 1, 64 ) : Between( 64, 600 );
	const float	turn = Between( 0, 7 );
	// one in eight guests is short of room
	const int	maxPoints = Random( 8 ) ? MAX_POINTS : (int)Random( 24 ) - 1;
	const int	maxPieces = Random( 8 ) ? MAX_PIECES : 1 + (int)Random( 6 );
	vec3_t		polygon[80], at, normal, right, up, path;
	uint64_t	hash = 14695981039346656037ull;
	int			result;

	Aim( at, normal );
	if ( Random( 3 ) == 0 ) {		// hit at an angle
		for ( int i = 0; i < 3; i++ ) normal[i] += Between( -1.2f, 1.2f );
		VectorNormalize( normal );
	}
	PerpendicularVector( right, normal );
	CrossProduct( right, normal, up );
	if ( Random( 16 ) == 0 ) VectorInverse( up );		// wrong way round
	for ( int i = 0; i < count; i++ ) {
		const float angle = turn + i * 2 * (float)M_PI / count;

		VectorMA( at, radius * cosf( angle ), right, polygon[i] );
		VectorMA( polygon[i], radius * sinf( angle ), up, polygon[i] );
	}
	VectorScale( normal, paths[Random( ARRAY_LEN( paths ) )], path );
	if ( Random( 100 ) == 0 ) {		// nonsense
		static const float odd[] = { NAN, INFINITY, -INFINITY, 1e30f, 150000, -150000 };

		if ( Random( 2 ) ) polygon[Random( count )][Random( 3 )] = odd[Random( 6 )];
		else path[Random( 3 )] = odd[Random( 6 )];
	}
	meshes.integer = Random( 2 );

	memset( points, 0x55, sizeof( points ) );
	memset( pieces, 0x55, sizeof( pieces ) );
	if ( number % 16 == 0 ) {		// the answer overwrites the question
		memcpy( points, polygon, count * sizeof( vec3_t ) );
		result = R_MarkFragments( count, points, path, maxPoints, points[0], maxPieces, pieces );
	} else {
		result = R_MarkFragments( count, polygon, path, maxPoints, points[0], maxPieces, pieces );
	}
	for ( float *p = points[0]; p < points[ARRAY_LEN( points )]; p++ ) {
		if ( isnan( *p ) ) *p = 12345;	// any NaN is as good as another
	}
	hash = Hash( hash, points, ARRAY_LEN( points ) * 3, qtrue );
	hash = Hash( hash, pieces, sizeof( pieces ) / 4, qfalse );
	printf( "v%d %d corners %d meshes %d pieces %d of %d %016llx\n", version, number, count,
		meshes.integer, result, maxPieces, (unsigned long long)hash );
}

int main( int argc, char **argv ) {
	int kinds[16];

	ri.Printf = Printf;
	ri.Error = Error;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = KeepFile;
	ri.Hunk_Alloc = HunkAlloc;
	ri.Malloc = Alloc;
	ri.Free = free;
	tr.defaultShader = calloc( sizeof( shader_t ), 1 );

	hostFault = atoi( argv[1] );
	mapPath = argv[2];
	for ( version = 0; version < VERSIONS; version++ ) {
		state = 2463534242u + version;
		tr.worldMapLoaded = qfalse;
		RE_LoadWorldMap( "maps/test.bsp" );
		memset( kinds, 0, sizeof( kinds ) );
		for ( int i = 0; i < tr.world->numsurfaces; i++ ) {
			kinds[*tr.world->surfaces[i].data]++;
		}
		printf( "v%d world flat %d curved %d mesh %d\n", version, kinds[SF_FACE], kinds[SF_GRID],
			kinds[SF_TRIANGLES] );
		for ( int i = 0; i < atoi( argv[3] ); i++ ) {
			Project( i );
		}
	}
	printf( "done\n" );
	return 0;
}
