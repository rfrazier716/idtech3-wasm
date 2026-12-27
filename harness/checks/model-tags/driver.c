/* Model tags, C arm: the C R_LerpTag and R_ModelBounds of
   renderergl2/tr_model.c (IDT3_C_TAGS), asked for the size of
   models and the place of their tags. The Rust arm is drive.rs,
   calling rust/render natively with the same case generation.

   argv: fault queries directory model... (fault is for the Rust
   arm; the C arm ignores it). Everything is loaded by the
   renderer's own RE_RegisterModel: the files named, then
   generated MD3 and MDR files. Prints one line for each
   question: a hash of every value that comes back. Then
   "done". */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_model.c"

#ifdef IDT3_C_TAGS
#define PlaceOfTag	R_LerpTag
#define SizeOfModel	R_ModelBounds
#else
#define PlaceOfTag	R_PlaceOfTag
#define SizeOfModel	R_SizeOfModel
#endif

#define GROUPS	40
#define GROUP	12
#define NAMES	64

trGlobals_t		tr;
glconfig_t		glConfig;
glRefConfig_t	glRefConfig;
refimport_t		ri;
int				hostFault;

// ------------------------------------------------ what tr_model.c calls

void R_IssuePendingRenderCommands( void ) {}
static shader_t someShader;
shader_t *R_FindShader( const char *name, int lightmap, qboolean mip ) { return &someShader; }
void R_VaoPackNormal( int16_t *out, vec3_t v ) {}
void R_VaoPackTangent( int16_t *out, vec4_t v ) {}
void R_VaoUnpackNormal( vec3_t v, int16_t *pack ) { VectorSet( v, 0, 0, 1 ); }
void R_CalcTexDirs( vec3_t sdir, vec3_t tdir, const vec3_t v1, const vec3_t v2, const vec3_t v3,
	const vec2_t w1, const vec2_t w2, const vec2_t w3 ) {
	VectorClear( sdir );
	VectorClear( tdir );
}
vec_t R_CalcTangentSpace( vec3_t tangent, vec3_t bitangent, const vec3_t normal, const vec3_t sdir,
	const vec3_t tdir ) {
	return 1;
}
vao_t *R_CreateVao( const char *name, byte *vertexes, int vertexesSize, byte *indexes, int indexesSize,
	vaoUsage_t usage ) {
	static vao_t vao;
	return &vao;
}
void Vao_SetVertexPointers( vao_t *vao ) {}

static void QDECL Printf( int level, const char *format, ... ) {
	va_list	arguments;

	va_start( arguments, format );
	vprintf( format, arguments );
	va_end( arguments );
}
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

// ------------------------------------------------ files

static const char	*directory;

// Generated, under the names that the renderer asks for
static struct { char name[MAX_QPATH + 20]; byte *data; int length; } made[GROUP * 4];
static int	numMade;

static char	names[NAMES][MAX_QPATH + 1];	// of the tags seen so far in this group
static int	numNames;

static void SeeName( const char *name, int size ) {
	char	*seen = names[numNames < NAMES ? numNames++ : Random( NAMES )];

	memcpy( seen, name, size );
	seen[size] = 0;
}

static void SeeTags( const byte *file ) {
	const md3Header_t	*md3 = (const md3Header_t *)file;
	const mdrHeader_t	*mdr = (const mdrHeader_t *)file;

	if ( md3->ident == MD3_IDENT ) {
		for ( int i = 0; i < md3->numTags; i++ ) SeeName( ( (md3Tag_t *)( file + md3->ofsTags ) )[i].name, MAX_QPATH );
	} else if ( mdr->ident == MDR_IDENT ) {
		for ( int i = 0; i < mdr->numTags; i++ ) SeeName( ( (mdrTag_t *)( file + mdr->ofsTags ) )[i].name, 32 );
	}
}

static long ReadFile( const char *name, void **buffer ) {
	char	path[1024];
	FILE	*f;
	long	length;

	*buffer = NULL;
	for ( int i = 0; i < numMade; i++ ) {
		if ( strcmp( made[i].name, name ) ) continue;
		*buffer = malloc( made[i].length );		// exactly as long as the file
		memcpy( *buffer, made[i].data, made[i].length );
		SeeTags( *buffer );
		return made[i].length;
	}
	snprintf( path, sizeof( path ), "%s/%s", directory, name );
	if ( !( f = fopen( path, "rb" ) ) ) return -1;
	fseek( f, 0, SEEK_END );
	length = ftell( f );
	rewind( f );
	*buffer = malloc( length );
	fread( *buffer, 1, length, f );
	fclose( f );
	SeeTags( *buffer );
	return length;
}

static void Make( const char *name, const void *data, int length ) {
	snprintf( made[numMade].name, sizeof( made[0].name ), "%s", name );
	made[numMade].data = memcpy( malloc( length ), data, length );
	made[numMade++].length = length;
}

static void RandomBounds( vec3_t bounds[2] ) {
	for ( int i = 0; i < 6; i++ ) bounds[i / 3][i % 3] = Between( -100, 100 );
}

static void TagName( char *out, int size ) {
	static const char	*common[] = { "tag_head", "tag_torso", "tag_weapon", "tag_flash", "TAG_HEAD", "", "tag_barrel" };
	const int			kind = Random( 8 );

	memset( out, 0, size );
	if ( kind == 0 ) memset( out, 'x', size - Random( 3 ) );	// up to the last byte, and no end
	else strcpy( out, common[kind - 1] );
}

static float Axis( void ) { return Random( 20 ) ? Between( -1, 1 ) : 0; }

static int MakeMd3( byte *out, int frames ) {
	md3Header_t	*h = (md3Header_t *)out;
	md3Frame_t	*frame = (md3Frame_t *)( h + 1 );
	md3Tag_t	*tag = (md3Tag_t *)( frame + frames );

	memset( h, 0, sizeof( *h ) );
	h->ident = MD3_IDENT;
	h->version = Random( 15 ) ? MD3_VERSION : 14;
	h->numFrames = frames;
	h->numTags = Random( 6 );
	h->ofsFrames = (byte *)frame - out;
	h->ofsTags = h->numTags ? (byte *)tag - out : 0;
	for ( int i = 0; i < frames; i++ ) {
		memset( frame + i, 0, sizeof( *frame ) );
		RandomBounds( frame[i].bounds );
	}
	for ( int i = 0; i < frames * h->numTags; i++, tag++ ) {
		TagName( tag->name, sizeof( tag->name ) );
		for ( int j = 0; j < 3; j++ ) tag->origin[j] = Between( -50, 50 );
		for ( int j = 0; j < 9; j++ ) tag->axis[j / 3][j % 3] = Axis();
		if ( Random( 20 ) == 0 ) VectorClear( tag->axis[Random( 3 )] );
	}
	h->ofsSurfaces = h->ofsEnd = (byte *)tag - out;
	return h->ofsEnd;
}

static int MakeMdr( byte *out, int frames ) {
	mdrHeader_t		*h = (mdrHeader_t *)out;
	const qboolean	packed = Random( 2 );
	byte			*at = (byte *)( h + 1 );
	mdrTag_t		*tag;

	memset( h, 0, sizeof( *h ) );
	h->ident = MDR_IDENT;
	h->version = Random( 15 ) ? MDR_VERSION : 3;
	h->numFrames = frames;
	h->numBones = 1 + Random( 20 );
	h->ofsFrames = ( packed ? -1 : 1 ) * ( at - out );
	for ( int i = 0; i < frames; i++ ) {
		mdrFrame_t	*frame = (mdrFrame_t *)at;

		memset( at, 0, 56 );
		RandomBounds( frame->bounds );
		at += packed ? offsetof( mdrCompFrame_t, bones ) : offsetof( mdrFrame_t, bones );
		for ( int j = 0; j < h->numBones * 12; j++ ) {
			if ( packed ) {
				*(uint16_t *)at = Random( 65536 );
				at += 2;
			} else {
				*(float *)at = j % 4 == 3 ? Between( -50, 50 ) : Axis();
				at += 4;
			}
		}
	}
	h->ofsLODs = h->ofsTags = at - out;
	h->numTags = Random( 6 );
	tag = (mdrTag_t *)at;
	for ( int i = 0; i < h->numTags; i++, tag++ ) {
		tag->boneIndex = Random( h->numBones );
		TagName( tag->name, sizeof( tag->name ) );
	}
	h->ofsEnd = (byte *)tag - out;
	return h->ofsEnd;
}

// ------------------------------------------------ questions

static uint64_t hash;

static void Mix( const void *data, int words ) {
	for ( int i = 0; i < words; i++ ) {
		uint32_t word = ( (const uint32_t *)data )[i];

		if ( ( word & 0x7fffffff ) > 0x7f800000 ) word = 12345;	// any NaN is as good as another
		hash = ( hash ^ word ) * 1099511628211ull;
	}
}

static int Frame( void ) {
	static const int far[] = { 1024, 65536, 0x7fffffff };

	switch ( Random( 10 ) ) {
	case 0:		return far[Random( 3 )];
	case 1:
	case 2:		return Random( 300 );
	default:	return Random( 8 );
	}
}

static void Size( const char *kind, qhandle_t handle ) {
	vec3_t	bounds[3];

	memset( bounds, 0x55, sizeof( bounds ) );
	SizeOfModel( handle, bounds[0], bounds[1] );
	hash = 14695981039346656037ull;
	Mix( bounds, 9 );
	printf( "%s size %d %016llx\n", kind, handle, (unsigned long long)hash );
}

static void Tag( const char *kind, qhandle_t handle ) {
	static const float	parts[] = { 0, 1, 0.5f, -0.5f, 3, NAN, INFINITY, 1e-40f };
	orientation_t		place[2];
	char				name[MAX_QPATH + 1];
	const int			from = Frame(), to = Random( 4 ) ? Frame() : from;
	const float			part = Random( 4 ) ? Between( 0, 1 ) : parts[Random( 8 )];
	int					found;

	strcpy( name, numNames && Random( 8 ) ? names[Random( numNames )] : "tag_nowhere" );
	if ( Random( 12 ) == 0 ) name[0] ^= 32;					// other case
	if ( Random( 12 ) == 0 ) name[Random( MAX_QPATH )] = 0;	// cut off
	memset( place, 0x55, sizeof( place ) );
	found = PlaceOfTag( place, handle, from, to, part, name );
	hash = 14695981039346656037ull;
	Mix( place, 24 );
	printf( "%s tag %d %s %d %d %g %s %016llx\n", kind, handle, name, from, to, part,
		found ? "found" : "none", (unsigned long long)hash );
}

// ------------------------------------------------ models

static void Restart( void ) {		// as the renderer does
	memset( &tr, 0, sizeof( tr ) );
	R_ModelInit();
	numNames = 0;
}

static void Files( int count, char **paths, int queries ) {
	for ( int i = 0; i < count; i++ ) {
		qhandle_t	handle;

		numNames = 0;
		handle = RE_RegisterModel( paths[i] );
		printf( "file %s %d\n", paths[i], handle );
		Size( "file", handle );
		for ( int j = 0; j < queries; j++ ) Tag( "file", handle );
	}
	for ( int i = 0; i < tr.numModels; i++ ) Size( "file", i );		// they have not changed places
}

// What has no file: a part of a map, and an IQM
static void BuiltByHand( void ) {
	static bmodel_t		brush;
	static iqmData_t	iqm[2];
	static float		joints[24], bounds[6];
	model_t				*model;

	model = R_AllocModel();
	model->type = MOD_BRUSH;
	model->bmodel = &brush;
	RandomBounds( brush.bounds );

	for ( int i = 0; i < 24; i++ ) joints[i] = Between( -2, 2 );
	for ( int i = 0; i < 6; i++ ) bounds[i] = Between( -90, 90 );
	for ( int i = 0; i < 2; i++ ) {
		iqm[i].num_joints = 2;
		iqm[i].jointNames = "tag_head\0tag_torso";
		iqm[i].bindJoints = joints;
		iqm[i].bounds = i ? bounds : NULL;
		model = R_AllocModel();
		model->type = MOD_IQM;
		model->modelData = &iqm[i];
	}
}

static void Generated( int group, int queries ) {
	static byte	file[1 << 20];

	for ( ; numMade; numMade-- ) free( made[numMade - 1].data );
	Restart();
	for ( int i = 0; i < GROUP; i++ ) {
		const int	frames = Random( 4 ) ? 1 + Random( 8 ) : 100 + Random( 100 );
		char		name[MAX_QPATH];

		if ( i % 2 ) {
			Com_sprintf( name, sizeof( name ), "g%d/m%d.mdr", group, i );
			Make( name, file, MakeMdr( file, frames ) );
		} else {
			// Coarser versions may be there, and have tags of their own
			const int	details = Random( 3 );

			for ( int lod = 0; lod <= details; lod++ ) {
				Com_sprintf( name, sizeof( name ), lod ? "g%d/m%d_%d.md3" : "g%d/m%d.md3", group, i, lod );
				Make( name, file, MakeMd3( file, frames ) );
			}
			Com_sprintf( name, sizeof( name ), "g%d/m%d.md3", group, i );
		}
		printf( "made %s %d\n", name, RE_RegisterModel( name ) );
	}
	BuiltByHand();
	for ( int i = -2; i < tr.numModels + 3; i++ ) Size( "made", i );
	for ( int i = 0; i < queries; i++ ) {
		const qhandle_t	handle = (int)Random( tr.numModels + 4 ) - 2;
		const model_t	*model = R_GetModelByHandle( handle );

		Tag( model->type == MOD_MDR ? "mdr" : model->type == MOD_IQM ? "iqm" : "made", handle );
	}
}

int main( int argc, char **argv ) {
	const int queries = atoi( argv[2] );

	ri.Printf = Printf;
	ri.Error = Error;
	ri.FS_ReadFile = ReadFile;
	ri.FS_FreeFile = free;
	ri.Hunk_Alloc = HunkAlloc;
	ri.Malloc = Alloc;
	ri.Free = free;
	hostFault = atoi( argv[1] );
	directory = argv[3];
	state = 2463534242u;
	Restart();
	Files( argc - 4, argv + 4, queries );
	for ( int i = 0; i < GROUPS; i++ ) Generated( i, queries * 10 );
	printf( "done\n" );
	return 0;
}
