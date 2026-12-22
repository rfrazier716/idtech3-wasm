/*
 * Reads definitions of materials with the renderer's own ParseShader and
 * FinishShader, and prints what came out. dump.rs prints the same from
 * rust/render; the lines have to be equal.
 *
 * usage: driver CASES
 * CASES has a line "NAME LENGTH SETTING..." for each case and then LENGTH
 * bytes, the text behind the name.
 *
 * The state is printed in the middle of FinishShader, behind its loop over the
 * stages. What follows there picks GLSL programs.
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>

#include "renderergl2/tr_local.h"

/* An unclosed quote makes the C parser read on behind the end of the text,
   where it finds remains of the text before compression. Here it finds zeros. */
static int CompressAndClear( char *text ) {
	const size_t	before = strlen( text );
	const int		after = COM_Compress( text );

	memset( text + after, 0, before - after );
	return after;
}

/* FixFatLightmapTexCoords asks for r_mergeLightmaps, at the right moment. */
static void PrintMaterial( void );
static cvar_t zero;
#define r_mergeLightmaps ( PrintMaterial(), &zero )
#define IDT3_C_SHADER_TEXT
#include "renderergl2/tr_shader.c"
#undef r_mergeLightmaps

trGlobals_t		tr;
glconfig_t		glConfig;
refimport_t		ri;
backEndData_t	*backEndData;
static jmp_buf	fatal;

static cvar_t	ignoreDstAlpha, genNormalMaps, parallaxMapping, baseNormalX, baseNormalY, baseParallax,
				baseSpecular, baseGloss, pbr, sunShadows, greyscale, detailTextures;
cvar_t	*r_ignoreDstAlpha = &ignoreDstAlpha, *r_genNormalMaps = &genNormalMaps,
		*r_parallaxMapping = &parallaxMapping, *r_baseNormalX = &baseNormalX, *r_baseNormalY = &baseNormalY,
		*r_baseParallax = &baseParallax, *r_baseSpecular = &baseSpecular, *r_baseGloss = &baseGloss,
		*r_pbr = &pbr, *r_sunShadows = &sunShadows, *r_greyscale = &greyscale,
		*r_detailTextures = &detailTextures;
cvar_t	*r_normalMapping = &zero, *r_specularMapping = &zero, *r_deluxeMapping = &zero, *r_vertexLight = &zero,
		*r_uiFullScreen = &zero, *r_sunlightMode = &zero, *r_printShaders = &zero;

// ------------------------------------------------ what is requested

#define MAX_REQUESTS	256

static image_t	images[MAX_REQUESTS], white, substitute, lightmap, deluxemap, videos[MAX_REQUESTS];
static image_t	*lightmaps[1] = { &lightmap }, *deluxemaps[1] = { &deluxemap };
static char		requests[1 << 19];
static int		numRequests, numVideos, videoRequest[MAX_REQUESTS];

static qboolean Missing( const char *name ) { return strstr( name, "missing" ) != NULL; }

image_t *R_FindImageFile( const char *name, imgType_t type, imgFlags_t flags ) {
	const int number = numRequests++;

	sprintf( requests + strlen( requests ), "request %d picture <%s> type %d mip %d picmip %d clamp %d light %d normals %d\n",
		number, name, type, !!( flags & IMGFLAG_MIPMAP ), !!( flags & IMGFLAG_PICMIP ),
		!!( flags & IMGFLAG_CLAMPTOEDGE ), !( flags & IMGFLAG_NOLIGHTSCALE ), !!( flags & IMGFLAG_GENNORMALMAP ) );
	return Missing( name ) ? NULL : &images[number];
}

static int PlayCinematic( const char *name, int x, int y, int w, int h, int bits ) {
	const int number = numRequests++;

	sprintf( requests + strlen( requests ), "request %d video <%s>\n", number, name );
	if ( Missing( name ) ) {
		return -1;
	}
	// the engine has 16 of these; more than that would be a full table
	videoRequest[numVideos] = number;
	tr.scratchImage[numVideos] = &videos[numVideos];
	return numVideos++;
}

static void PrintPicture( const image_t *image ) {
	if ( !image ) printf( " none" );
	else if ( image == &substitute ) printf( " substitute" );
	else if ( image == &white ) printf( " white" );
	else if ( image == &lightmap ) printf( " lightmap" );
	else if ( image == &deluxemap ) printf( " deluxemap" );
	else if ( image >= videos && image < videos + MAX_REQUESTS ) printf( " video%d", videoRequest[image - videos] );
	else printf( " file%d", (int)( image - images ) );
}

// ------------------------------------------------ what came out

static void PrintNumbers( const float *values, int count ) {
	for ( int i = 0; i < count; i++ ) {
		// The bits of a NaN depend on the machine
		if ( values[i] != values[i] ) printf( " nan" );
		else {
			floatint_t bits = { .f = values[i] };

			printf( " %08x", bits.ui );
		}
	}
}

static void PrintWave( const waveForm_t *wave, qboolean shape ) {
	if ( shape ) printf( " shape%d", wave->func );
	PrintNumbers( &wave->base, 1 );
	PrintNumbers( &wave->amplitude, 1 );
	PrintNumbers( &wave->phase, 1 );
	PrintNumbers( &wave->frequency, 1 );
}

static void PrintStage( const shaderStage_t *stage ) {
	const textureBundle_t *bundle = &stage->bundle[0];

	printf( "stage pictures" );
	for ( int i = 0; i < MAX( 1, bundle->numImageAnimations ); i++ ) {
		PrintPicture( bundle->image[i] );
	}
	printf( "\n speed" );
	PrintNumbers( &bundle->imageAnimationSpeed, 1 );
	// Without a handle, drawing reads in front of an array
	if ( bundle->isVideoMap && bundle->videoMapHandle >= 0 ) {
		printf( "\n video %d", videoRequest[bundle->videoMapHandle] );
	}
	printf( "\n light %d holds %d detail %d", bundle->isLightmap, stage->type, stage->isDetail );
	printf( "\n color %d", stage->rgbGen );
	if ( stage->rgbGen == CGEN_WAVEFORM ) PrintWave( &stage->rgbWave, qtrue );
	if ( stage->rgbGen == CGEN_CONST ) {
		printf( " %d %d %d", stage->constantColor[0], stage->constantColor[1], stage->constantColor[2] );
	}
	printf( "\n alpha %d", stage->alphaGen );
	if ( stage->alphaGen == AGEN_WAVEFORM ) PrintWave( &stage->alphaWave, qtrue );
	if ( stage->alphaGen == AGEN_CONST ) printf( " %d", stage->constantColor[3] );
	printf( "\n mapping %d", bundle->tcGen );
	if ( bundle->tcGen == TCGEN_VECTOR ) PrintNumbers( bundle->tcGenVectors[0], 6 );
	for ( int i = 0; i < bundle->numTexMods; i++ ) {
		const texModInfo_t *mod = &bundle->texMods[i];

		printf( "\n motion %d", mod->type );
		switch ( mod->type ) {
		case TMOD_TRANSFORM: PrintNumbers( mod->matrix[0], 4 ); PrintNumbers( mod->translate, 2 ); break;
		case TMOD_TURBULENT: PrintWave( &mod->wave, qfalse ); break;
		case TMOD_SCROLL: PrintNumbers( mod->scroll, 2 ); break;
		case TMOD_SCALE: PrintNumbers( mod->scale, 2 ); break;
		case TMOD_STRETCH: PrintWave( &mod->wave, qtrue ); break;
		case TMOD_ROTATE: PrintNumbers( &mod->rotateSpeed, 1 ); break;
		default: break;
		}
	}
	printf( "\n bits %08x fade %d", stage->stateBits, stage->adjustColorsForFog );
	printf( "\n normal" );
	PrintNumbers( stage->normalScale, 4 );
	printf( "\n reflectance" );
	PrintNumbers( stage->specularScale, 4 );
	printf( "\n" );
}

static float	sortBefore;
static qboolean	stageless;

static void PrintMaterial( void ) {
	unsigned long long time = 0x7ff8000000000000ull;

	if ( shader.clampTime == shader.clampTime ) {
		memcpy( &time, &shader.clampTime, sizeof( time ) );
	}
	stageless = !shader.isSky;
	printf( "usable %d explicit %d portal %d", !shader.defaultShader, shader.explicitlyDefined, shader.isPortal );
	PrintNumbers( &shader.portalRange, 1 );
	printf( " cull %d raised %d mergeable %d nomip %d nopicmip %d surface %x contents %x time %016llx\n",
		shader.cullType, shader.polygonOffset, shader.entityMergable, shader.noMipMaps, shader.noPicMip,
		shader.surfaceFlags, shader.contentFlags, time );
	printf( "fog" );
	PrintNumbers( shader.fogParms.color, 3 );
	PrintNumbers( &shader.fogParms.depthForOpaque, 1 );
	printf( "\n" );
	if ( shader.isSky ) {
		printf( "sky" );
		PrintNumbers( &shader.sky.cloudHeight, 1 );
		for ( int i = 0; i < 6; i++ ) PrintPicture( shader.sky.outerbox[i] );
		for ( int i = 0; i < 6; i++ ) PrintPicture( shader.sky.innerbox[i] );
		printf( "\n" );
	}
	for ( int i = 0; i < shader.numDeforms; i++ ) {
		const deformStage_t *deform = &shader.deforms[i];

		printf( "deform %d", deform->deformation );
		switch ( deform->deformation ) {
		case DEFORM_WAVE: PrintNumbers( &deform->deformationSpread, 1 ); PrintWave( &deform->deformationWave, qtrue ); break;
		case DEFORM_NORMALS:
			PrintNumbers( &deform->deformationWave.amplitude, 1 );
			PrintNumbers( &deform->deformationWave.frequency, 1 );
			break;
		case DEFORM_BULGE:
			PrintNumbers( &deform->bulgeWidth, 1 );
			PrintNumbers( &deform->bulgeHeight, 1 );
			PrintNumbers( &deform->bulgeSpeed, 1 );
			break;
		case DEFORM_MOVE: PrintNumbers( deform->moveVector, 3 ); PrintWave( &deform->deformationWave, qtrue ); break;
		default: break;
		}
		printf( "\n" );
	}
	for ( int i = 0; i < MAX_SHADER_STAGES; i++ ) {
		if ( stages[i].active ) {
			stageless = qfalse;
			PrintStage( &stages[i] );
		}
	}
	sortBefore = shader.sort;
}

// ------------------------------------------------ what tr_shader.c calls

static char	notes[1 << 19];

static void QDECL Printf( int level, const char *format, ... ) {
	va_list	args;

	sprintf( notes + strlen( notes ), "note %d ", level == PRINT_DEVELOPER );
	va_start( args, format );
	vsprintf( notes + strlen( notes ), format, args );
	va_end( args );
}

void QDECL Com_Printf( const char *format, ... ) {
	va_list	args;

	strcat( notes, "note 0 " );
	va_start( args, format );
	vsprintf( notes + strlen( notes ), format, args );
	va_end( args );
}

static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	va_list	args;

	printf( "fatal %d ", level );
	va_start( args, format );
	vprintf( format, args );
	va_end( args );
	printf( "\n" );
	longjmp( fatal, 1 );
}

void QDECL Com_Error( int level, const char *format, ... ) {
	printf( "engine error %s\n", format );
	exit( 1 );
}

static void *HunkAlloc( int size, ha_pref preference ) { return calloc( size + 16, 1 ); }

static float	cloudHeight;
static qboolean	cloudsChanged;
void R_InitSkyTexCoords( float height ) { cloudHeight = height; cloudsChanged = qtrue; }

// ------------------------------------------------ cases

static void Set( cvar_t *cvar ) {
	float value;

	scanf( " %f", &value );
	cvar->value = value;
	cvar->integer = value;
}

static qboolean Case( void ) {
	static backEndData_t	commands;
	char		name[256], *text, *at;
	int			length;
	cvar_t		hasLightmap, hasDeluxe;
	shader_t	*made;
	// Numbers no definition has
	const float	untouched = -1234.5f;

	if ( scanf( " %255s %d", name, &length ) != 2 ) {
		return qfalse;
	}
	Set( r_ignoreDstAlpha ); Set( r_genNormalMaps ); Set( r_parallaxMapping );
	Set( r_baseNormalX ); Set( r_baseNormalY ); Set( r_baseParallax );
	Set( r_baseSpecular ); Set( r_baseGloss ); Set( r_pbr );
	Set( r_sunShadows ); Set( r_greyscale ); Set( r_detailTextures );
	Set( &hasLightmap ); Set( &hasDeluxe );
	getchar();
	text = calloc( length + 16, 1 );
	fread( text, 1, length, stdin );
	CompressAndClear( text );

	Com_Memset( &tr, 0, sizeof( tr ) );
	tr.whiteImage = &white;
	tr.defaultImage = &substitute;
	tr.lightmaps = lightmaps;
	tr.deluxemaps = deluxemaps;
	tr.numLightmaps = 1;
	tr.worldDeluxeMapping = hasDeluxe.integer;
	tr.sunLight[0] = tr.sunShadowScale = tr.toneMinAvgMaxLevel[0] = untouched;
	backEndData = &commands;
	requests[0] = notes[0] = 0;
	numRequests = numVideos = 0;
	cloudsChanged = qfalse;
	// Left over from the material before, in the product too. README.md
	Com_Memset( texMods, 0, sizeof( texMods ) );
	InitShader( name, hasLightmap.integer ? 0 : LIGHTMAP_BY_VERTEX );

	printf( "case %s\n", name );
	if ( !setjmp( fatal ) ) {
		at = text;
		if ( !ParseShader( &at ) ) {
			shader.defaultShader = qtrue;	// as in R_FindShaderEx
		}
		made = FinishShader();
		printf( "sort" );
		// Passes that the GLSL programs make superfluous are another matter
		PrintNumbers( stageless ? &made->sort : &sortBefore, 1 );
		printf( "\n" );
	}
	if ( tr.sunLight[0] != untouched ) {
		printf( "sun" );
		PrintNumbers( tr.sunLight, 3 );
		PrintNumbers( tr.sunDirection, 3 );
		printf( "\n" );
	}
	if ( tr.sunShadows ) {
		printf( "sun shadow" );
		PrintNumbers( &tr.sunShadowScale, 1 );
		printf( "\n" );
	}
	if ( tr.toneMinAvgMaxLevel[0] != untouched ) {
		printf( "exposure" );
		PrintNumbers( tr.toneMinAvgMaxLevel, 3 );
		PrintNumbers( tr.autoExposureMinMax, 2 );
		printf( "\n" );
	}
	if ( cloudsChanged ) {
		printf( "clouds" );
		PrintNumbers( &cloudHeight, 1 );
		printf( "\n" );
	}
	fputs( requests, stdout );
	fputs( notes, stdout );
	free( text );
	return qtrue;
}

int main( int argc, char **argv ) {
	ri.Printf = Printf;
	ri.Error = Error;
	ri.Hunk_Alloc = HunkAlloc;
	ri.CIN_PlayCinematic = PlayCinematic;
	if ( !freopen( argv[1], "rb", stdin ) ) {
		return 1;
	}
	while ( Case() ) {}
	printf( "done\n" );
	return 0;
}
