/* Light grid, C arm: the C light code of renderergl2/tr_light.c
   (IDT3_C_LIGHTING), asked for the light at many points. The
   Rust arm is drive.rs, calling rust/render natively with the
   same case generation.

   argv: fault queries map... (fault is for the Rust arm; the
   C arm ignores it). Each map is loaded by the renderer's own
   RE_LoadWorldMap. Generated grids follow, which go through
   its R_LoadLightGrid. Prints one line for each question: a
   hash of every value that comes back. Then "done". */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_bsp.c"

#define GRIDS	60

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;
int				qglesMajorVersion = 3;

static cvar_t	zero, subdivisions = { .value = 4 }, hdr, bright;
static cvar_t	ambientScale, directedScale, debugLight;
cvar_t	*r_cubeMapping = &zero, *r_cubemapSize = &zero, *r_fullbright = &zero, *r_hdr = &hdr,
		*r_lightmap = &zero, *r_mapOverBrightBits = &bright, *r_mergeLightmaps = &zero,
		*r_singleShader = &zero, *r_vertexLight = &zero, *r_subdivisions = &subdivisions,
		*r_ambientScale = &ambientScale, *r_directedScale = &directedScale, *r_debugLight = &debugLight;

static const char	*mapPath;
static float		*hdrColors;
static int			hdrLength;

// ------------------------------------------------ what tr_bsp.c calls

void R_LoadMarkSurfaces( const void *map, long length ) {}
void R_BindNullVao( void ) {}
model_t *R_AllocModel( void ) { return calloc( sizeof( model_t ), 1 ); }
qboolean R_CalcTangentVectors( srfVert_t *v[3] ) { return qtrue; }
void R_VaoPackColor( uint16_t *out, vec4_t c ) {}
void R_VaoPackNormal( int16_t *out, vec3_t v ) {
	for ( int i = 0; i < 3; i++ ) out[i] = (int)( v[i] * 32767 );
}
void R_VaoUnpackNormal( vec3_t v, int16_t *pack ) { VectorScale( pack, 1 / 32767.0f, v ); }
static shader_t someShader;
shader_t *R_FindShaderEx( const char *name, int lightmap, qboolean mip, int real ) { return &someShader; }
shader_t *R_FindShader( const char *name, int lightmap, qboolean mip ) { return &someShader; }
void R_RemapShader( const char *from, const char *to, const char *offset ) {}

static uint64_t hash;

// For entities, whose light only goes to the shaders, -0 is 0: C leaves the
// sign on the direction of no light at all.
static qboolean	zeroIsZero;

static void Mix( const void *data, int words ) {
	for ( int i = 0; i < words; i++ ) {
		uint32_t word = ( (const uint32_t *)data )[i];

		if ( ( word & 0x7fffffff ) > 0x7f800000 ) word = 12345;	// any NaN is as good as another
		if ( zeroIsZero && word == 0x80000000u ) word = 0;
		hash = ( hash ^ word ) * 1099511628211ull;
	}
}

static void QDECL Printf( int level, const char *format, ... ) {
	char	text[1024];
	va_list	arguments;

	va_start( arguments, format );
	vsnprintf( text, sizeof( text ), format, arguments );
	va_end( arguments );
	if ( !strncmp( text, "amb", 3 ) || strstr( text, "light grid" ) ) printf( "%s", text );
}
static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	printf( "error %s\n", format );
	exit( 1 );
}
static void *Alloc( int size ) { return calloc( size + 16, 1 ); }
static void *HunkAlloc( int size, ha_pref preference ) { return calloc( size + 16, 1 ); }

static long ReadFile( const char *name, void **buffer ) {
	FILE	*f;
	long	length;

	if ( strstr( name, "lightgrid.raw" ) ) {
		*buffer = hdrColors;
		return hdrLength;
	}
	f = fopen( mapPath, "rb" );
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

// ------------------------------------------------ questions

// Mostly inside the grid, on its planes at times, sometimes far outside.
static void Place( vec3_t point ) {
	const world_t	*w = &s_worldData;
	const int		kind = Random( 10 );

	for ( int i = 0; i < 3; i++ ) {
		const float	size = w->lightGridSize[i];
		const float	extent = size * w->lightGridBounds[i];

		if ( kind == 0 ) point[i] = w->lightGridOrigin[i] + size * (int)Random( w->lightGridBounds[i] + 1 );
		else if ( kind == 1 ) point[i] = w->lightGridOrigin[i] + Between( -2 * extent, 3 * extent );
		else point[i] = w->lightGridOrigin[i] + Between( -size, extent );
	}
	if ( Random( 100 ) == 0 ) {		// nonsense
		static const float odd[] = { NAN, INFINITY, -INFINITY, 1e30f, -1e30f, 3e9f, -3e9f, 1e-40f };

		point[Random( 3 )] = odd[Random( 8 )];
	}
}

static void Direction( vec3_t out ) {
	do {
		for ( int i = 0; i < 3; i++ ) out[i] = Between( -1, 1 );
	} while ( !VectorNormalize( out ) );
}

static void Guest( int number ) {
	vec3_t	point, answer[3], normal, toward;
	int		known;

	memset( answer, 0x55, sizeof( answer ) );
	memset( toward, 0x55, sizeof( toward ) );
	Place( point );
	Direction( normal );
	hash = 14695981039346656037ull;
	known = R_LightForPoint( point, answer[0], answer[1], answer[2] );
	Mix( answer, 9 );
	printf( "point %d %d %016llx", number, known, (unsigned long long)hash );
	hash = 14695981039346656037ull;
	known = R_LightDirForPoint( point, toward, normal, &s_worldData );
	Mix( toward, 3 );
	printf( " surface %d %016llx\n", known, (unsigned long long)hash );
}

static void Entity( int number ) {
	static dlight_t	lamps[MAX_DLIGHTS];
	trRefEntity_t	ent;
	trRefdef_t		scene;
	float			*point;

	memset( &ent, 0, sizeof( ent ) );
	memset( &scene, 0, sizeof( scene ) );
	Place( ent.e.origin );
	Place( ent.e.lightingOrigin );
	for ( int i = 0; i < 3; i++ ) Direction( ent.e.axis[i] );
	if ( Random( 3 ) == 0 ) ent.e.renderfx |= RF_LIGHTING_ORIGIN;
	if ( Random( 3 ) == 0 ) ent.e.renderfx |= RF_FIRST_PERSON;
	if ( Random( 5 ) == 0 ) scene.rdflags |= RDF_NOWORLDMODEL;
	if ( Random( 50 ) == 0 ) ent.lightingCalculated = qtrue;
	point = ent.e.renderfx & RF_LIGHTING_ORIGIN ? ent.e.lightingOrigin : ent.e.origin;

	scene.dlights = lamps;
	scene.num_dlights = Random( 3 ) ? Random( 4 ) : Random( MAX_DLIGHTS + 1 );
	for ( int i = 0; i < scene.num_dlights; i++ ) {
		const float reach = Random( 6 ) ? Between( 1, 400 ) : 0;	// 0: in the same place

		for ( int j = 0; j < 3; j++ ) {
			lamps[i].origin[j] = point[j] + Between( -reach, reach );
			lamps[i].color[j] = Between( 0, 1 );
		}
		lamps[i].radius = Between( 0, Random( 4 ) ? 100 : 600 );
	}
	debugLight.integer = Random( 8 ) == 0;
	tr.identityLight = 1.0f / ( 1 << Random( 3 ) );
	Direction( tr.sunDirection );

	R_SetupEntityLighting( &scene, &ent );
	hash = 14695981039346656037ull;
	zeroIsZero = qtrue;
	Mix( ent.ambientLight, 3 );
	Mix( ent.directedLight, 3 );
	Mix( ent.lightDir, 3 );
	Mix( ent.modelLightDir, 3 );
	zeroIsZero = qfalse;
	printf( "entity %d lamps %d calculated %d %016llx\n", number, scene.num_dlights,
		ent.lightingCalculated, (unsigned long long)hash );
}

static void Ask( const char *name, int queries ) {
	const world_t	*w = &s_worldData;

	printf( "%s: %d x %d x %d\n", name, w->lightGridBounds[0], w->lightGridBounds[1], w->lightGridBounds[2] );
	for ( int i = 0; i < queries; i++ ) {
		static const float scales[] = { 0.6f, 1, 1, 0, 2.5f };

		ambientScale.value = scales[Random( 5 )];
		directedScale.value = scales[Random( 5 )];
		Guest( i );
		Entity( i );
	}
}

// ------------------------------------------------ worlds

static void Map( const char *path, int queries ) {
	mapPath = path;
	tr.worldMapLoaded = qfalse;
	bright.integer = 2;
	hdr.integer = 0;
	RE_LoadWorldMap( "maps/test.bsp" );
	Ask( "map", queries );
	// what R_CalcVertexLightDirs made of it
	for ( int i = 0; i < s_worldData.numsurfaces; i++ ) {
		const srfBspSurface_t *surface = (srfBspSurface_t *)s_worldData.surfaces[i].data;

		if ( surface->surfaceType != SF_FACE && surface->surfaceType != SF_GRID
			&& surface->surfaceType != SF_TRIANGLES ) continue;
		hash = 14695981039346656037ull;
		for ( int j = 0; j < surface->numVerts; j++ ) {
			const int direction[3] = { surface->verts[j].lightdir[0], surface->verts[j].lightdir[1],
				surface->verts[j].lightdir[2] };

			Mix( direction, 3 );
		}
		printf( "vertices %d %d %016llx\n", i, surface->numVerts, (unsigned long long)hash );
	}
}

static void Generated( int number, int queries ) {
	static bmodel_t	model;
	lump_t			lump = { 0 };
	int				count = 1;
	const int		walls = number % 4 == 0 ? 2 : 10;
	byte			*samples;

	memset( &s_worldData, 0, sizeof( s_worldData ) );
	s_worldData.bmodels = &model;
	for ( int i = 0; i < 3; i++ ) {
		const int	cells = number % 5 == 0 && i == number % 3 ? 0 : Random( 9 );	// 0: one sample thick
		const float	size = number % 3 ? 64 << ( i == 2 ) : Between( 10, 300 );
		const float	low = size * ( (int)Random( 20 ) - 10 );

		s_worldData.lightGridSize[i] = size;
		model.bounds[0][i] = low - size / 4;
		model.bounds[1][i] = low + size * ( cells + 0.25f );
		count *= cells + 1;
	}
	lump.filelen = count * 8 + ( number % 20 == 19 ? 8 : 0 );		// the last does not fit the map
	samples = calloc( lump.filelen, 1 );
	for ( int i = 0; i < lump.filelen; i++ ) samples[i] = Random( 3 ) ? Random( 256 ) : Random( 8 );
	for ( int i = 0; i < count; i++ ) {
		if ( Random( walls ) == 0 ) memset( samples + i * 8, 0, 6 );
	}
	fileBase = samples;
	tr.world = &s_worldData;
	bright.integer = Random( 3 );
	hdr.integer = number % 3 == 1;
	if ( hdr.integer ) {
		hdrLength = count * 6 * sizeof( float );
		hdrColors = calloc( hdrLength, 1 );
		for ( int i = 0; i < count; i++ ) {
			if ( Random( walls ) ) {
				for ( int j = 0; j < 6; j++ ) hdrColors[i * 6 + j] = Between( 0, 300 );
			}
		}
	}
	R_LoadLightGrid( &lump );
	Ask( hdr.integer ? "generated hdr" : "generated", queries );
}

int main( int argc, char **argv ) {
	const int queries = atoi( argv[2] );

	ri.Printf = Printf;
	ri.Error = Error;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = KeepFile;
	ri.Hunk_Alloc = HunkAlloc;
	ri.Malloc = Alloc;
	ri.Free = free;
	ri.ftol = Q_ftol;
	tr.defaultShader = &someShader;
	for ( int i = 0; i < FUNCTABLE_SIZE; i++ ) {	// as in R_Init
		tr.sinTable[i] = sin( DEG2RAD( i * 360.0f / ( (float)( FUNCTABLE_SIZE - 1 ) ) ) );
	}

	hostFault = atoi( argv[1] );
	state = 2463534242u;
	for ( int i = 3; i < argc; i++ ) {
		Map( argv[i], queries );
	}
	for ( int i = 0; i < GRIDS; i++ ) {
		Generated( i, queries / 10 );
	}
	printf( "done\n" );
	return 0;
}
