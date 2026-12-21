/*
 * Material catalog oracle (C reference): runs the unchanged tr_shader.c
 * (R_InitShaders / CreateInternalShaders / CreateExternalShaders /
 * R_FindShaderEx / RE_RegisterShader* / RE_RegisterShaderFromImage /
 * R_FindShaderByName / R_GetShaderByHandle / R_RemapShader / R_ShaderList_f)
 * over scripted sessions and prints every request, note, handle, insertion
 * index, compiled material pass, vertex attribute mask, fog pass, and sorted
 * draw order. dump.rs prints the exact same output from rust/render.
 */
#include <setjmp.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "renderergl2/tr_local.h"

void RB_StageIteratorGeneric( void ) {}
void RB_StageIteratorSky( void ) {}

#define IDT3_C_SHADER_TEXT
#include "renderergl2/tr_shader.c"

trGlobals_t		tr;
glconfig_t		glConfig;
refimport_t		ri;
backEndData_t	*backEndData;

static jmp_buf	fatal;
static qboolean	inFatalGuard;

static cvar_t	ignoreDstAlpha, genNormalMaps, parallaxMapping, baseNormalX, baseNormalY, baseParallax,
				baseSpecular, baseGloss, pbr, sunShadows, greyscale, detailTextures;
static cvar_t	normalMapping, specularMapping, deluxeMapping, vertexLight, uiFullScreen,
				mergeLightmaps, sunlightMode, printShaders;

cvar_t	*r_ignoreDstAlpha = &ignoreDstAlpha, *r_genNormalMaps = &genNormalMaps,
		*r_parallaxMapping = &parallaxMapping, *r_baseNormalX = &baseNormalX, *r_baseNormalY = &baseNormalY,
		*r_baseParallax = &baseParallax, *r_baseSpecular = &baseSpecular, *r_baseGloss = &baseGloss,
		*r_pbr = &pbr, *r_sunShadows = &sunShadows, *r_greyscale = &greyscale,
		*r_detailTextures = &detailTextures;
cvar_t	*r_normalMapping = &normalMapping, *r_specularMapping = &specularMapping,
		*r_deluxeMapping = &deluxeMapping, *r_vertexLight = &vertexLight,
		*r_uiFullScreen = &uiFullScreen, *r_mergeLightmaps = &mergeLightmaps,
		*r_sunlightMode = &sunlightMode, *r_printShaders = &printShaders;

// ------------------------------------------------ arena for hunk resets

#define MAX_HUNK_ALLOCS 131072
static void		*hunkAllocs[MAX_HUNK_ALLOCS];
static int		numHunkAllocs;

static void *HunkAlloc( int size, ha_pref preference ) {
	void *p = calloc( (size_t)size + 16, 1 );
	if ( !p ) {
		fprintf( stderr, "HunkAlloc OOM (%d)\n", size );
		exit( 1 );
	}
	if ( numHunkAllocs < MAX_HUNK_ALLOCS ) {
		hunkAllocs[numHunkAllocs++] = p;
	}
	return p;
}

static void ResetHunk( void ) {
	for ( int i = 0; i < numHunkAllocs; i++ ) {
		free( hunkAllocs[i] );
	}
	numHunkAllocs = 0;
}

// ------------------------------------------------ virtual scripts FS

#define MAX_SCRIPT_FILES 256
typedef struct {
	char	name[128];
	char	*data;
	int		len;
} scriptFile_t;

static scriptFile_t	scriptFiles[MAX_SCRIPT_FILES];
static int			numScriptFiles;

static char **MockListFiles( const char *directory, const char *extension, int *numfiles ) {
	char **list = malloc( (size_t)( numScriptFiles + 1 ) * sizeof( char * ) );
	for ( int i = 0; i < numScriptFiles; i++ ) {
		list[i] = strdup( scriptFiles[i].name );
	}
	list[numScriptFiles] = NULL;
	*numfiles = numScriptFiles;
	return list;
}

static void MockFreeFileList( char **list ) {
	if ( !list ) return;
	for ( int i = 0; list[i]; i++ ) free( list[i] );
	free( list );
}

static long MockReadFile( const char *qpath, void **buffer ) {
	if ( strncmp( qpath, "scripts/", 8 ) != 0 ) return -1;
	const char *base = qpath + 8;
	for ( int i = 0; i < numScriptFiles; i++ ) {
		if ( strcmp( scriptFiles[i].name, base ) == 0 ) {
			if ( buffer ) {
				char *copy = calloc( (size_t)scriptFiles[i].len + 16, 1 );
				memcpy( copy, scriptFiles[i].data, (size_t)scriptFiles[i].len );
				*buffer = copy;
			}
			return scriptFiles[i].len;
		}
	}
	return -1;
}

static void MockFreeFile( void *buffer ) { free( buffer ); }

// ------------------------------------------------ images & videos

#define MAX_IMG_POOL 65536
#define MAX_LM_POOL  64
#define MAX_VID_POOL 4096

static image_t	*imgPool;
static int		numImgs;
static image_t	builtinDefault, builtinWhite, builtinDlight;
static image_t	lmImages[MAX_LM_POOL], dlImages[MAX_LM_POOL];
static image_t	*lmPtrs[MAX_LM_POOL], *dlPtrs[MAX_LM_POOL];
static image_t	vidImages[MAX_VID_POOL];
static int		numVids;
static int		extMode;

static qboolean EndsWith( const char *s, const char *suffix ) {
	size_t sl = strlen( s ), sufl = strlen( suffix );
	return sl >= sufl && strcmp( s + sl - sufl, suffix ) == 0;
}

static qboolean ImageMissing( const char *name, imgType_t type, imgFlags_t flags ) {
	if ( strstr( name, "missing" ) != NULL ) return qtrue;
	if ( extMode == 1 ) {
		if ( strcmp( name, "projectionShadow" ) == 0 ||
			 strcmp( name, "flareShader" ) == 0 ||
			 strcmp( name, "sun" ) == 0 ||
			 strcmp( name, "gfx/2d/sunflare" ) == 0 ) {
			return qtrue;
		}
	} else if ( extMode == 2 ) {
		if ( strcmp( name, "gfx/2d/sunflare" ) == 0 ) {
			return qtrue;
		}
	}
	if ( type == IMGTYPE_NORMALHEIGHT && ( EndsWith( name, "_nh" ) || strstr( name, "trunc_nh" ) != NULL ) ) {
		return !( strstr( name, "hasnh" ) != NULL || strstr( name, "bothn" ) != NULL );
	}
	if ( type == IMGTYPE_NORMAL && ( EndsWith( name, "_n" ) || strstr( name, "trunc_n" ) != NULL ) ) {
		return !( strstr( name, "hasn" ) != NULL || strstr( name, "bothn" ) != NULL );
	}
	if ( type == IMGTYPE_COLORALPHA && ( flags & IMGFLAG_NOLIGHTSCALE ) ) {
		return strstr( name, "hass" ) == NULL;
	}
	return qfalse;
}

static char		*reqBuf, *noteBuf;
static size_t	reqLen, reqCap, noteLen, noteCap;
static qboolean	inListMode;

static void AppendBuf( char **buf, size_t *len, size_t *cap, const char *s ) {
	size_t n = strlen( s );
	if ( *len + n + 1 > *cap ) {
		*cap = ( *cap ? *cap * 2 : 65536 ) + n + 1;
		*buf = realloc( *buf, *cap );
	}
	memcpy( *buf + *len, s, n + 1 );
	*len += n;
}

static void FlushEvents( void ) {
	if ( reqLen ) {
		fwrite( reqBuf, 1, reqLen, stdout );
		reqLen = 0;
		reqBuf[0] = '\0';
	}
	if ( noteLen ) {
		fwrite( noteBuf, 1, noteLen, stdout );
		noteLen = 0;
		noteBuf[0] = '\0';
	}
}

static qboolean suppressLog;

image_t *R_FindImageFile( const char *name, imgType_t type, imgFlags_t flags ) {
	char line[1024];
	if ( ImageMissing( name, type, flags ) ) {
		snprintf( line, sizeof( line ), "req img miss <%s> type %d flags %02x\n", name, (int)type, (unsigned)flags );
		if ( !suppressLog ) AppendBuf( &reqBuf, &reqLen, &reqCap, line );
		return NULL;
	}
	if ( numImgs >= MAX_IMG_POOL ) {
		fprintf( stderr, "imgPool full\n" );
		exit( 1 );
	}
	int id = numImgs++;
	image_t *img = &imgPool[id];
	memset( img, 0, sizeof( *img ) );
	Q_strncpyz( img->imgName, name, sizeof( img->imgName ) );
	img->type = type;
	img->flags = flags;
	snprintf( line, sizeof( line ), "req img %d <%s> type %d flags %02x\n", id, name, (int)type, (unsigned)flags );
	if ( !suppressLog ) AppendBuf( &reqBuf, &reqLen, &reqCap, line );
	return img;
}

static int PlayCinematic( const char *name, int x, int y, int w, int h, int bits ) {
	char line[1024];
	if ( strstr( name, "missing" ) != NULL ) {
		snprintf( line, sizeof( line ), "req vid miss <%s>\n", name );
		if ( !suppressLog ) AppendBuf( &reqBuf, &reqLen, &reqCap, line );
		return -1;
	}
	int id = numVids++;
	int slot = id & 31;
	image_t *img = &vidImages[slot];
	memset( img, 0, sizeof( *img ) );
	Q_strncpyz( img->imgName, "*scratch", sizeof( img->imgName ) );
	img->flags = IMGFLAG_PICMIP | IMGFLAG_CLAMPTOEDGE;
	tr.scratchImage[slot] = img;
	snprintf( line, sizeof( line ), "req vid %d <%s>\n", slot, name );
	if ( !suppressLog ) AppendBuf( &reqBuf, &reqLen, &reqCap, line );
	return slot;
}

// ------------------------------------------------ ri callbacks

static int cmdArgcValue = 1;
static int CmdArgc( void ) { return cmdArgcValue; }

static void QDECL Printf( int level, const char *format, ... ) {
	if ( suppressLog ) return;
	char msg[4096];
	va_list args;
	va_start( args, format );
	vsnprintf( msg, sizeof( msg ), format, args );
	va_end( args );
	if ( inListMode ) {
		fputs( msg, stdout );
		return;
	}
	char line[4200];
	snprintf( line, sizeof( line ), "note %d %s", level == PRINT_DEVELOPER ? 1 : 0, msg );
	AppendBuf( &noteBuf, &noteLen, &noteCap, line );
}

void QDECL Com_Printf( const char *format, ... ) {
	if ( suppressLog ) return;
	char msg[4096];
	va_list args;
	va_start( args, format );
	vsnprintf( msg, sizeof( msg ), format, args );
	va_end( args );
	char line[4200];
	snprintf( line, sizeof( line ), "note 0 %s", msg );
	AppendBuf( &noteBuf, &noteLen, &noteCap, line );
}

static __attribute__((noreturn)) void QDECL Error( int level, const char *format, ... ) {
	char msg[4096];
	va_list args;
	va_start( args, format );
	vsnprintf( msg, sizeof( msg ), format, args );
	va_end( args );
	char line[4200];
	snprintf( line, sizeof( line ), "fatal %d %s\n", level, msg );
	AppendBuf( &noteBuf, &noteLen, &noteCap, line );
	if ( inFatalGuard ) {
		longjmp( fatal, 1 );
	}
	fprintf( stderr, "unguarded error: %s\n", msg );
	exit( 1 );
}

void QDECL Com_Error( int level, const char *format, ... ) {
	fprintf( stderr, "Com_Error: %s\n", format );
	exit( 1 );
}

static float	cloudHeight;
static qboolean	cloudsChanged;
void R_InitSkyTexCoords( float height ) { cloudHeight = height; cloudsChanged = qtrue; }

// ------------------------------------------------ printers

static void PrintFloats( const float *v, int n ) {
	for ( int i = 0; i < n; i++ ) {
		if ( v[i] != v[i] ) printf( " nan" );
		else {
			floatint_t fi = { .f = v[i] };
			printf( " %08x", fi.ui );
		}
	}
}

static void PrintDoubleBits( double d ) {
	unsigned long long bits = 0x7ff8000000000000ull;
	if ( d == d ) memcpy( &bits, &d, sizeof( bits ) );
	printf( " %016llx", bits );
}

static void PrintWave( const waveForm_t *w, qboolean withShape ) {
	if ( withShape ) printf( " s%d", w->func );
	PrintFloats( &w->base, 1 );
	PrintFloats( &w->amplitude, 1 );
	PrintFloats( &w->phase, 1 );
	PrintFloats( &w->frequency, 1 );
}

static void PrintImageRef( const image_t *img ) {
	if ( !img ) printf( " none" );
	else if ( img == &builtinDefault ) printf( " default" );
	else if ( img == &builtinWhite ) printf( " white" );
	else if ( img == &builtinDlight ) printf( " dlight" );
	else if ( img >= lmImages && img < lmImages + MAX_LM_POOL ) printf( " lm%d", (int)( img - lmImages ) );
	else if ( img >= dlImages && img < dlImages + MAX_LM_POOL ) printf( " dl%d", (int)( img - dlImages ) );
	else if ( img >= vidImages && img < vidImages + MAX_VID_POOL ) printf( " vid%d", (int)( img - vidImages ) );
	else if ( img >= imgPool && img < imgPool + MAX_IMG_POOL ) printf( " img%d", (int)( img - imgPool ) );
	else printf( " unknown" );
}

static void PrintBundle( int idx, const textureBundle_t *b ) {
	printf( "  b%d pics", idx );
	int count = MAX( 1, b->numImageAnimations );
	for ( int i = 0; i < count; i++ ) {
		PrintImageRef( b->image[i] );
	}
	printf( " spd" );
	PrintFloats( &b->imageAnimationSpeed, 1 );
	if ( b->isVideoMap && b->videoMapHandle >= 0 ) {
		printf( " vid %d", b->videoMapHandle );
	}
	printf( " lm %d map %d", b->isLightmap ? 1 : 0, b->tcGen );
	if ( b->tcGen == TCGEN_VECTOR ) {
		PrintFloats( b->tcGenVectors[0], 6 );
	}
	for ( int i = 0; i < b->numTexMods; i++ ) {
		const texModInfo_t *m = &b->texMods[i];
		printf( " mod %d", m->type );
		switch ( m->type ) {
		case TMOD_TRANSFORM: PrintFloats( m->matrix[0], 4 ); PrintFloats( m->translate, 2 ); break;
		case TMOD_TURBULENT: PrintWave( &m->wave, qfalse ); break;
		case TMOD_SCROLL: PrintFloats( m->scroll, 2 ); break;
		case TMOD_SCALE: PrintFloats( m->scale, 2 ); break;
		case TMOD_STRETCH: PrintWave( &m->wave, qtrue ); break;
		case TMOD_ROTATE: PrintFloats( &m->rotateSpeed, 1 ); break;
		default: break;
		}
	}
	printf( "\n" );
}

static void PrintEntry( const shader_t *sh ) {
	const char *path = sh->optimalStageIteratorFunc == RB_StageIteratorSky ? "sky"
		: ( sh->optimalStageIteratorFunc == RB_StageIteratorGeneric ? "gen" : "oth" );
	int remap = sh->remappedShader ? sh->remappedShader->index : -1;
	printf( "entry %d sorted %d name <%s> lm %d def %d exp %d sort",
		sh->index, sh->sortedIndex, sh->name, sh->lightmapIndex,
		sh->defaultShader ? 1 : 0, sh->explicitlyDefined ? 1 : 0 );
	PrintFloats( &sh->sort, 1 );
	printf( " fogp %d path %s attr %x remap %d toff",
		sh->fogPass, path, sh->vertexAttribs, remap );
	PrintDoubleBits( sh->timeOffset );
	printf( "\n" );

	printf( " flags portal %d prange", sh->isPortal ? 1 : 0 );
	PrintFloats( &sh->portalRange, 1 );
	printf( " cull %d raised %d merge %d nomip %d nopicmip %d surf %x cont %x clamp",
		sh->cullType, sh->polygonOffset ? 1 : 0, sh->entityMergable ? 1 : 0,
		sh->noMipMaps ? 1 : 0, sh->noPicMip ? 1 : 0, sh->surfaceFlags, sh->contentFlags );
	PrintDoubleBits( sh->clampTime );
	printf( "\n" );

	printf( " fog" );
	PrintFloats( sh->fogParms.color, 3 );
	PrintFloats( &sh->fogParms.depthForOpaque, 1 );
	printf( "\n" );

	if ( sh->isSky ) {
		printf( " sky" );
		PrintFloats( &sh->sky.cloudHeight, 1 );
		for ( int i = 0; i < 6; i++ ) PrintImageRef( sh->sky.outerbox[i] );
		for ( int i = 0; i < 6; i++ ) PrintImageRef( sh->sky.innerbox[i] );
		printf( "\n" );
	}
	for ( int i = 0; i < sh->numDeforms; i++ ) {
		const deformStage_t *d = &sh->deforms[i];
		printf( " deform %d", d->deformation );
		switch ( d->deformation ) {
		case DEFORM_WAVE: PrintFloats( &d->deformationSpread, 1 ); PrintWave( &d->deformationWave, qtrue ); break;
		case DEFORM_NORMALS:
			PrintFloats( &d->deformationWave.amplitude, 1 );
			PrintFloats( &d->deformationWave.frequency, 1 );
			break;
		case DEFORM_BULGE:
			PrintFloats( &d->bulgeWidth, 1 );
			PrintFloats( &d->bulgeHeight, 1 );
			PrintFloats( &d->bulgeSpeed, 1 );
			break;
		case DEFORM_MOVE: PrintFloats( d->moveVector, 3 ); PrintWave( &d->deformationWave, qtrue ); break;
		default: break;
		}
		printf( "\n" );
	}
	for ( int i = 0; i < sh->numUnfoggedPasses; i++ ) {
		const shaderStage_t *st = sh->stages[i];
		printf( " pass" );
		if ( st->glslShaderGroup == tr.lightallShader ) {
			printf( " lit:%x", st->glslShaderIndex );
		} else {
			printf( " gen" );
		}
		printf( " bits %08x fade %d detail %d", st->stateBits, st->adjustColorsForFog, st->isDetail ? 1 : 0 );
		printf( " c %d", st->rgbGen );
		if ( st->rgbGen == CGEN_WAVEFORM ) PrintWave( &st->rgbWave, qtrue );
		if ( st->rgbGen == CGEN_CONST ) printf( " %d %d %d", st->constantColor[0], st->constantColor[1], st->constantColor[2] );
		printf( " a %d", st->alphaGen );
		if ( st->alphaGen == AGEN_WAVEFORM ) PrintWave( &st->alphaWave, qtrue );
		if ( st->alphaGen == AGEN_CONST ) printf( " %d", st->constantColor[3] );
		printf( " nrm" );
		PrintFloats( st->normalScale, 4 );
		printf( " ref" );
		PrintFloats( st->specularScale, 4 );
		printf( "\n" );
		for ( int b = 0; b < 5; b++ ) {
			if ( b == 0 || st->bundle[b].image[0] ) {
				PrintBundle( b, &st->bundle[b] );
			}
		}
	}
}

// ------------------------------------------------ input helpers

static void ReadCvarF( cvar_t *cv ) {
	float v = 0;
	if ( scanf( " %f", &v ) != 1 ) exit( 2 );
	cv->value = v;
	cv->integer = (int)v;
}

static void ReadCvarI( cvar_t *cv ) {
	int v = 0;
	if ( scanf( " %d", &v ) != 1 ) exit( 2 );
	cv->integer = v;
	cv->value = (float)v;
}

static char *ReadBytes( int *outLen ) {
	int len = 0;
	if ( scanf( " %d", &len ) != 1 ) exit( 2 );
	int ch = getchar(); // single separating space or newline
	(void)ch;
	char *buf = calloc( (size_t)len + 16, 1 );
	if ( len > 0 && fread( buf, 1, (size_t)len, stdin ) != (size_t)len ) exit( 2 );
	buf[len] = '\0';
	if ( outLen ) *outLen = len;
	return buf;
}

// ------------------------------------------------ session runner

static void InitBuiltinsImages( void ) {
	memset( &builtinDefault, 0, sizeof( builtinDefault ) );
	Q_strncpyz( builtinDefault.imgName, "*default", sizeof( builtinDefault.imgName ) );
	builtinDefault.flags = IMGFLAG_MIPMAP;

	memset( &builtinWhite, 0, sizeof( builtinWhite ) );
	Q_strncpyz( builtinWhite.imgName, "*white", sizeof( builtinWhite.imgName ) );
	builtinWhite.flags = IMGFLAG_NONE;

	memset( &builtinDlight, 0, sizeof( builtinDlight ) );
	Q_strncpyz( builtinDlight.imgName, "*dlight", sizeof( builtinDlight.imgName ) );
	builtinDlight.flags = IMGFLAG_CLAMPTOEDGE;

	imgFlags_t lmFlags = IMGFLAG_NOLIGHTSCALE | IMGFLAG_NO_COMPRESSION | IMGFLAG_CLAMPTOEDGE;
	for ( int i = 0; i < MAX_LM_POOL; i++ ) {
		memset( &lmImages[i], 0, sizeof( lmImages[i] ) );
		snprintf( lmImages[i].imgName, sizeof( lmImages[i].imgName ),
			r_mergeLightmaps->integer ? "_fatlightmap%d" : "*lightmap%d", i );
		lmImages[i].flags = lmFlags;
		lmPtrs[i] = &lmImages[i];

		memset( &dlImages[i], 0, sizeof( dlImages[i] ) );
		snprintf( dlImages[i].imgName, sizeof( dlImages[i].imgName ),
			r_mergeLightmaps->integer ? "_fatdeluxemap%d" : "*deluxemap%d", i );
		dlImages[i].type = IMGTYPE_DELUXE;
		dlImages[i].flags = lmFlags;
		dlPtrs[i] = &dlImages[i];
	}
}

static qboolean RunSession( void ) {
	static backEndData_t commands;
	char tok[64], label[128];
	if ( scanf( " %63s", tok ) != 1 ) return qfalse;
	if ( strcmp( tok, "END" ) == 0 ) return qfalse;
	if ( strcmp( tok, "SESSION" ) != 0 ) {
		fprintf( stderr, "expected SESSION, got %s\n", tok );
		exit( 2 );
	}
	if ( scanf( " %127s %d", label, &extMode ) != 2 ) exit( 2 );

	int permedia2 = 0;
	if ( scanf( " %63s", tok ) != 1 || strcmp( tok, "SETTINGS" ) != 0 ) exit( 2 );
	ReadCvarF( r_ignoreDstAlpha ); ReadCvarF( r_genNormalMaps ); ReadCvarF( r_parallaxMapping );
	ReadCvarF( r_baseNormalX ); ReadCvarF( r_baseNormalY ); ReadCvarF( r_baseParallax );
	ReadCvarF( r_baseSpecular ); ReadCvarF( r_baseGloss ); ReadCvarF( r_pbr );
	ReadCvarF( r_sunShadows ); ReadCvarF( r_greyscale ); ReadCvarF( r_detailTextures );
	ReadCvarI( r_normalMapping ); ReadCvarI( r_specularMapping ); ReadCvarI( r_deluxeMapping );
	ReadCvarI( r_vertexLight ); ReadCvarI( r_uiFullScreen ); ReadCvarI( r_mergeLightmaps );
	ReadCvarI( r_sunlightMode ); ReadCvarI( r_printShaders );
	if ( scanf( " %d", &permedia2 ) != 1 ) exit( 2 );

	int numLm = 0, deluxe = 0, cols = 0, rows = 0;
	if ( scanf( " %63s %d %d %d %d", tok, &numLm, &deluxe, &cols, &rows ) != 5 || strcmp( tok, "ATLAS" ) != 0 ) exit( 2 );

	// Read script files
	for ( int i = 0; i < numScriptFiles; i++ ) free( scriptFiles[i].data );
	numScriptFiles = 0;
	int nfiles = 0;
	if ( scanf( " %63s %d", tok, &nfiles ) != 2 || strcmp( tok, "FILES" ) != 0 ) exit( 2 );
	for ( int i = 0; i < nfiles; i++ ) {
		if ( scanf( " %63s %127s", tok, scriptFiles[i].name ) != 2 || strcmp( tok, "FILE" ) != 0 ) exit( 2 );
		scriptFiles[i].data = ReadBytes( &scriptFiles[i].len );
		numScriptFiles++;
	}

	// Reset renderer state cleanly for this session
	ResetHunk();
	Com_Memset( &tr, 0, sizeof( tr ) );
	Com_Memset( &glConfig, 0, sizeof( glConfig ) );
	Com_Memset( hashTable, 0, sizeof( hashTable ) );
	Com_Memset( shaderTextHashTable, 0, sizeof( shaderTextHashTable ) );
	Com_Memset( texMods, 0, sizeof( texMods ) );
	s_shaderText = NULL;
	numImgs = 0;
	numVids = 0;
	cloudsChanged = qfalse;
	glConfig.hardwareType = permedia2 ? GLHW_PERMEDIA2 : GLHW_GENERIC;
	InitBuiltinsImages();
	tr.defaultImage = &builtinDefault;
	tr.whiteImage = &builtinWhite;
	tr.dlightImage = &builtinDlight;
	tr.lightmaps = lmPtrs;
	tr.deluxemaps = dlPtrs;
	tr.numLightmaps = numLm;
	tr.worldDeluxeMapping = deluxe ? qtrue : qfalse;
	tr.fatLightmapCols = cols;
	tr.fatLightmapRows = rows;
	backEndData = &commands;
	memset( &commands, 0, sizeof( commands ) );

	// Load scripts silently (script scanning is covered by material-scripts)
	suppressLog = qtrue;
	ScanAndLoadShaderFiles();
	suppressLog = qfalse;
	reqLen = noteLen = 0;
	if ( reqBuf ) reqBuf[0] = '\0';
	if ( noteBuf ) noteBuf[0] = '\0';

	printf( "session %s\n", label );

	int nops = 0;
	if ( scanf( " %63s %d", tok, &nops ) != 2 || strcmp( tok, "OPS" ) != 0 ) exit( 2 );
	for ( int op = 0; op < nops; op++ ) {
		if ( scanf( " %63s", tok ) != 1 ) exit( 2 );
		if ( strcmp( tok, "INIT" ) == 0 ) {
			CreateInternalShaders();
			CreateExternalShaders();
			printf( "op init def %d shad %d proj %d flare %d sun %d sunflare %d\n",
				tr.defaultShader->index, tr.shadowShader->index,
				tr.projectionShadowShader->index, tr.flareShader->index,
				tr.sunShader->index, tr.sunFlareShader->index );
			FlushEvents();
		} else if ( strcmp( tok, "FIND" ) == 0 ) {
			char *name = ReadBytes( NULL );
			int lm, mip, realLm;
			if ( scanf( " %d %d %d", &lm, &mip, &realLm ) != 3 ) exit( 2 );
			int before = tr.numShaders;
			Com_Memset( texMods, 0, sizeof( texMods ) );
			inFatalGuard = qtrue;
			if ( !setjmp( fatal ) ) {
				shader_t *sh = R_FindShaderEx( name, lm, mip ? qtrue : qfalse, realLm );
				inFatalGuard = qfalse;
				int inserted = tr.numShaders > before ? sh->sortedIndex : -1;
				printf( "op find h %d ins %d\n", sh->index, inserted );
			} else {
				inFatalGuard = qfalse;
				printf( "op find fatal\n" );
			}
			FlushEvents();
			free( name );
		} else if ( strcmp( tok, "REG" ) == 0 || strcmp( tok, "REG_NOMIP" ) == 0 ) {
			char *name = ReadBytes( NULL );
			int before = tr.numShaders;
			Com_Memset( texMods, 0, sizeof( texMods ) );
			inFatalGuard = qtrue;
			if ( !setjmp( fatal ) ) {
				qhandle_t h = ( tok[3] == '\0' ) ? RE_RegisterShader( name ) : RE_RegisterShaderNoMip( name );
				inFatalGuard = qfalse;
				int inserted = tr.numShaders > before ? tr.shaders[tr.numShaders - 1]->sortedIndex : -1;
				printf( "op %s h %d ins %d\n", tok[3] == '\0' ? "reg" : "reg_nomip", h, inserted );
			} else {
				inFatalGuard = qfalse;
				printf( "op %s fatal\n", tok[3] == '\0' ? "reg" : "reg_nomip" );
			}
			FlushEvents();
			free( name );
		} else if ( strcmp( tok, "REG_LM" ) == 0 ) {
			char *name = ReadBytes( NULL );
			int lm;
			if ( scanf( " %d", &lm ) != 1 ) exit( 2 );
			int before = tr.numShaders;
			Com_Memset( texMods, 0, sizeof( texMods ) );
			inFatalGuard = qtrue;
			if ( !setjmp( fatal ) ) {
				qhandle_t h = RE_RegisterShaderLightMap( name, lm );
				inFatalGuard = qfalse;
				int inserted = tr.numShaders > before ? tr.shaders[tr.numShaders - 1]->sortedIndex : -1;
				printf( "op reg_lm h %d ins %d\n", h, inserted );
			} else {
				inFatalGuard = qfalse;
				printf( "op reg_lm fatal\n" );
			}
			FlushEvents();
			free( name );
		} else if ( strcmp( tok, "REG_IMG" ) == 0 ) {
			char *name = ReadBytes( NULL );
			int lm = 0;
			if ( scanf( " %d", &lm ) != 1 ) exit( 2 );
			char *imgName = ReadBytes( NULL );
			unsigned imgFlags = 0;
			if ( scanf( " %x", &imgFlags ) != 1 ) exit( 2 );
			int id = numImgs++;
			image_t *img = &imgPool[id];
			memset( img, 0, sizeof( *img ) );
			Q_strncpyz( img->imgName, imgName, sizeof( img->imgName ) );
			img->flags = (imgFlags_t)imgFlags;
			int before = tr.numShaders;
			Com_Memset( texMods, 0, sizeof( texMods ) );
			qhandle_t h = RE_RegisterShaderFromImage( name, lm, img, qfalse );
			int inserted = tr.numShaders > before ? tr.shaders[tr.numShaders - 1]->sortedIndex : -1;
			printf( "op reg_img h %d ins %d\n", h, inserted );
			FlushEvents();
			free( name );
			free( imgName );
		} else if ( strcmp( tok, "FIND_LOADED" ) == 0 ) {
			char *name = ReadBytes( NULL );
			shader_t *sh = R_FindShaderByName( name );
			printf( "op find_loaded h %d\n", sh->index );
			FlushEvents();
			free( name );
		} else if ( strcmp( tok, "HANDLE" ) == 0 ) {
			int raw = 0;
			if ( scanf( " %d", &raw ) != 1 ) exit( 2 );
			shader_t *sh = R_GetShaderByHandle( raw );
			printf( "op handle h %d\n", sh->index );
			FlushEvents();
		} else if ( strcmp( tok, "REMAP" ) == 0 ) {
			char *from = ReadBytes( NULL );
			char *to = ReadBytes( NULL );
			int hasOff = 0;
			if ( scanf( " %d", &hasOff ) != 1 ) exit( 2 );
			char *off = hasOff ? ReadBytes( NULL ) : NULL;
			Com_Memset( texMods, 0, sizeof( texMods ) );
			inFatalGuard = qtrue;
			if ( !setjmp( fatal ) ) {
				R_RemapShader( from, to, off );
				inFatalGuard = qfalse;
				printf( "op remap ok\n" );
			} else {
				inFatalGuard = qfalse;
				printf( "op remap fatal\n" );
			}
			FlushEvents();
			free( from );
			free( to );
			free( off );
		} else if ( strcmp( tok, "LIST" ) == 0 ) {
			int sorted = 0;
			if ( scanf( " %d", &sorted ) != 1 ) exit( 2 );
			cmdArgcValue = sorted ? 2 : 1;
			printf( "op list %d\n", sorted );
			inListMode = qtrue;
			R_ShaderList_f();
			inListMode = qfalse;
			FlushEvents();
		} else if ( strcmp( tok, "DUMP_ALL" ) == 0 ) {
			printf( "dump count %d\n", tr.numShaders );
			for ( int i = 0; i < tr.numShaders; i++ ) {
				PrintEntry( tr.shaders[i] );
			}
			printf( "order" );
			for ( int i = 0; i < tr.numShaders; i++ ) {
				printf( " %d", tr.sortedShaders[i]->index );
			}
			printf( "\n" );
		} else {
			fprintf( stderr, "unknown op %s\n", tok );
			exit( 2 );
		}
	}

	if ( scanf( " %63s", tok ) != 1 || strcmp( tok, "END_SESSION" ) != 0 ) exit( 2 );
	return qtrue;
}

int main( int argc, char **argv ) {
	imgPool = calloc( MAX_IMG_POOL, sizeof( image_t ) );
	ri.Printf = Printf;
	ri.Error = Error;
	ri.Hunk_Alloc = HunkAlloc;
	ri.FS_ListFiles = MockListFiles;
	ri.FS_FreeFileList = MockFreeFileList;
	ri.FS_ReadFile = MockReadFile;
	ri.FS_FreeFile = MockFreeFile;
	ri.CIN_PlayCinematic = PlayCinematic;
	ri.Cmd_Argc = CmdArgc;

	if ( argc < 2 || !freopen( argv[1], "rb", stdin ) ) {
		fprintf( stderr, "usage: driver SCENARIOS\n" );
		return 1;
	}
	while ( RunSession() ) {}
	ResetHunk();
	for ( int i = 0; i < numScriptFiles; i++ ) free( scriptFiles[i].data );
	free( imgPool );
	free( reqBuf );
	free( noteBuf );
	printf( "done\n" );
	return 0;
}
