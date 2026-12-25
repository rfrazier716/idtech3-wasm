/*
 * idtech3-wasm: thin refexport_t shim over the Rust WebGL2 renderer.
 *
 * Keeps SDL2 window/WebGL2 context creation (sdl_glimp.c / sdl_gamma.c) and
 * JPEG encoding (tr_image_jpg.c) linked without modifying SDL. All rendering
 * state and drawing live in rust/render behind the opaque handle below.
 */
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef __EMSCRIPTEN__
#include <emscripten.h>
#endif

#include "../qcommon/q_shared.h"
#include "../qcommon/qcommon.h"
#include "../renderercommon/tr_common.h"
#include "../renderercommon/tr_public.h"

/* Provided by renderercommon/tr_image_jpg.c */
extern void RE_SaveJPG( char *filename, int quality, int image_width, int image_height, byte *image_buffer, int padding );
extern size_t RE_SaveJPGToBuffer( byte *buffer, size_t bufSize, int quality, int image_width, int image_height, byte *image_buffer, int padding );

/* Globals required by sdl_glimp.c, sdl_gamma.c, and tr_image_jpg.c */
refimport_t ri;
glconfig_t glConfig;

qboolean textureFilterAnisotropic = qfalse;
int maxAnisotropy = 0;
float displayAspect = 0.0f;
qboolean haveClampToEdge = qfalse;

cvar_t *r_stencilbits;
cvar_t *r_depthbits;
cvar_t *r_colorbits;
cvar_t *r_texturebits;
cvar_t *r_ext_multisample;
cvar_t *r_mode;
cvar_t *r_noborder;
cvar_t *r_fullscreen;
cvar_t *r_ignorehwgamma;
cvar_t *r_drawBuffer;
cvar_t *r_swapInterval;
cvar_t *r_allowExtensions;
cvar_t *r_ext_compressed_textures;
cvar_t *r_ext_multitexture;
cvar_t *r_ext_compiled_vertex_array;
cvar_t *r_ext_texture_env_add;
cvar_t *r_ext_texture_filter_anisotropic;
cvar_t *r_ext_max_anisotropy;
cvar_t *r_stereoEnabled;
cvar_t *r_saveFontData;

static cvar_t *r_customwidth;
static cvar_t *r_customheight;
static cvar_t *r_customPixelAspect;
static cvar_t *r_picmip;
static cvar_t *r_roundImagesDown;
static cvar_t *r_colorMipLevels;
static cvar_t *r_detailTextures;
static cvar_t *r_overBrightBits;
static cvar_t *r_mapOverBrightBits;
static cvar_t *r_gamma;
static cvar_t *r_intensity;
static cvar_t *r_textureMode;
static cvar_t *r_vertexLight;
static cvar_t *r_uiFullScreen;
static cvar_t *r_normalMapping;
static cvar_t *r_specularMapping;
static cvar_t *r_deluxeMapping;
static cvar_t *r_mergeLightmaps;
static cvar_t *r_sunlightMode;
static cvar_t *r_printShaders;
static cvar_t *r_genNormalMaps;
static cvar_t *r_clear;
static cvar_t *r_finish;
static cvar_t *r_offsetFactor;
static cvar_t *r_offsetUnits;
static cvar_t *r_screenshotJpegQuality;
static cvar_t *r_aviMotionJpegQuality;
static cvar_t *r_inGameVideo;
static cvar_t *r_subdivisions;
static cvar_t *r_lodCurveError;
static cvar_t *r_lodbias;
static cvar_t *r_lodscale;
static cvar_t *r_znear;
static cvar_t *r_zproj;
static cvar_t *r_fastsky;
static cvar_t *r_drawSun;
static cvar_t *r_dynamiclight;
static cvar_t *r_dlightBacks;
static cvar_t *r_facePlaneCull;
static cvar_t *r_drawworld;
static cvar_t *r_drawentities;
static cvar_t *r_nocurves;
static cvar_t *r_lightmap;
static cvar_t *r_portalOnly;
static cvar_t *r_noportals;
static cvar_t *r_nocull;
static cvar_t *r_novis;
static cvar_t *r_lockpvs;
static cvar_t *r_ambientScale;
static cvar_t *r_directedScale;
static cvar_t *r_railWidth;
static cvar_t *r_railCoreWidth;
static cvar_t *r_railSegmentLength;
static cvar_t *r_shadows;
static cvar_t *r_fullbright;
static cvar_t *r_singleShader;
static cvar_t *r_greyscale;
static cvar_t *r_baseNormalX;
static cvar_t *r_baseNormalY;
static cvar_t *r_baseParallax;
static cvar_t *r_baseSpecular;
static cvar_t *r_baseGloss;
static cvar_t *r_pbr;
static cvar_t *r_parallaxMapping;
static cvar_t *r_marksOnTriangleMeshes;
static cvar_t *r_perfCounters;
static cvar_t *r_displayRefresh;

typedef struct idt3_renderer_s idt3_renderer_t;

typedef struct {
	int has_fault;
	int fatal;
	char message[256];
} idt3_ref_fault_t;

_Static_assert( sizeof( idt3_ref_fault_t ) == 264, "idt3_ref_fault_t size mismatch" );
_Static_assert( offsetof( idt3_ref_fault_t, message ) == 8, "idt3_ref_fault_t offset mismatch" );

typedef struct {
	int vid_width;
	int vid_height;
	int device_supports_gamma;
	int overbright_bits;
	int map_overbright_bits;
	float gamma;
	float intensity;
	int picmip;
	int round_images_down;
	int color_mip_levels;
	int max_anisotropy;
	int detail_textures;
	int vertex_light;
	int ui_fullscreen;
	int normal_mapping;
	int specular_mapping;
	int deluxe_mapping;
	int merge_lightmaps;
	int sunlight_mode;
	int print_shaders;
	int gen_normal_maps;
	int clear;
	int finish;
	float offset_factor;
	float offset_units;
	int screenshot_jpeg_quality;
	int avi_motion_jpeg_quality;
	int in_game_video;
	float subdivisions;
	float lod_curve_error;
	int lod_bias;
	float lod_scale;
	float znear;
	float zproj;
	int fastsky;
	int draw_sun;
	int dynamic_light;
	int dlight_backs;
	int face_plane_cull;
	int draw_world;
	int draw_entities;
	int no_curves;
	int lightmap_only;
	int portal_only;
	int no_portals;
	int no_cull;
	int no_vis;
	int lock_pvs;
	float ambient_scale;
	float directed_scale;
	float rail_width;
	float rail_core_width;
	float rail_segment_length;
	int shadows;
	int fullbright;
	int single_shader;
	float greyscale;
	float base_normal_x;
	float base_normal_y;
	float base_parallax;
	float base_specular;
	float base_gloss;
	int pbr;
	int parallax_mapping;
	int marks_on_triangle_meshes;
	int perf_counters;
	char texture_mode[64];
} idt3_ref_cfg_t;

_Static_assert( sizeof( idt3_ref_cfg_t ) == 328, "idt3_ref_cfg_t size mismatch" );
_Static_assert( offsetof( idt3_ref_cfg_t, texture_mode ) == 264, "idt3_ref_cfg_t offset mismatch" );
_Static_assert( sizeof( glyphInfo_t ) == 80, "glyphInfo_t size mismatch" );
_Static_assert( sizeof( fontInfo_t ) == 20548, "fontInfo_t size mismatch" );
_Static_assert( offsetof( fontInfo_t, glyphScale ) == 20480, "fontInfo_t offset mismatch" );
_Static_assert( sizeof( refdef_t ) == 368, "refdef_t size mismatch" );
_Static_assert( offsetof( refdef_t, text ) == 112, "refdef_t offset mismatch" );
_Static_assert( sizeof( refEntity_t ) == 140, "refEntity_t size mismatch" );
_Static_assert( offsetof( refEntity_t, shaderRGBA ) == 116, "refEntity_t offset mismatch" );
_Static_assert( sizeof( polyVert_t ) == 24, "polyVert_t size mismatch" );
_Static_assert( sizeof( markFragment_t ) == 8, "markFragment_t size mismatch" );
_Static_assert( sizeof( orientation_t ) == 48, "orientation_t size mismatch" );

extern idt3_renderer_t *idt3_rs_ref_open( const idt3_ref_cfg_t *cfg, idt3_ref_fault_t *fault );
extern void idt3_rs_ref_shutdown( idt3_renderer_t *renderer );
extern void idt3_rs_ref_sync_config( idt3_renderer_t *renderer, const idt3_ref_cfg_t *cfg );
extern int idt3_rs_ref_overbright_bits( const idt3_renderer_t *renderer );
extern int idt3_rs_ref_register_shader( idt3_renderer_t *renderer, const char *name, int mip, idt3_ref_fault_t *fault );
extern void idt3_rs_ref_remap_shader( idt3_renderer_t *renderer, const char *oldName, const char *newName, const char *offset, idt3_ref_fault_t *fault );
extern void idt3_rs_ref_register_font( idt3_renderer_t *renderer, const char *fontName, int pointSize, fontInfo_t *outFont );
extern void idt3_rs_ref_begin_frame( idt3_renderer_t *renderer );
extern void idt3_rs_ref_end_frame( idt3_renderer_t *renderer );
extern void idt3_rs_ref_set_color( idt3_renderer_t *renderer, const float *rgba );
extern void idt3_rs_ref_stretch_pic( idt3_renderer_t *renderer, float x, float y, float w, float h, float s1, float t1, float s2, float t2, int hShader );
extern void idt3_rs_ref_stretch_raw( idt3_renderer_t *renderer, int x, int y, int w, int h, int cols, int rows, const byte *data, int client, int dirty, idt3_ref_fault_t *fault );
extern void idt3_rs_ref_upload_cinematic( idt3_renderer_t *renderer, int cols, int rows, const byte *data, int client, int dirty );
extern void idt3_rs_ref_queue_screenshot( idt3_renderer_t *renderer, const char *arg, int jpeg );
extern void idt3_rs_ref_take_video_frame( idt3_renderer_t *renderer, int width, int height, int motionJpeg );
extern void idt3_rs_ref_list_images( const idt3_renderer_t *renderer );
extern void idt3_rs_ref_list_shaders( const idt3_renderer_t *renderer, int sorted );
extern void idt3_rs_ref_load_world( idt3_renderer_t *renderer, const char *name, idt3_ref_fault_t *fault );
extern void idt3_rs_ref_set_vis_data( idt3_renderer_t *renderer, const byte *vis, int len );
extern void idt3_rs_ref_end_registration( idt3_renderer_t *renderer );
extern void idt3_rs_ref_clear_scene( idt3_renderer_t *renderer );
extern void idt3_rs_ref_add_entity( idt3_renderer_t *renderer, const refEntity_t *ent );
extern void idt3_rs_ref_add_poly( idt3_renderer_t *renderer, int hShader, int numVerts, const polyVert_t *verts, int numPolys );
extern void idt3_rs_ref_add_light( idt3_renderer_t *renderer, const float *org, float intensity, float r, float g, float b, int additive );
extern int idt3_rs_ref_light_for_point( const idt3_renderer_t *renderer, const float *point, float *ambientOut, float *directedOut, float *dirOut );
extern void idt3_rs_ref_render_scene( idt3_renderer_t *renderer, const refdef_t *fd, idt3_ref_fault_t *fault );
extern int idt3_rs_ref_mark_fragments( idt3_renderer_t *renderer, int numPoints, const vec3_t *points, const float *projection, int maxPoints, vec3_t pointBuffer, int maxFragments, markFragment_t *fragmentBuffer );
extern int idt3_rs_ref_entity_token( idt3_renderer_t *renderer, char *buf, int size );
extern int idt3_rs_ref_register_model( idt3_renderer_t *renderer, const char *name );
extern int idt3_rs_ref_register_skin( idt3_renderer_t *renderer, const char *name );
extern int idt3_rs_ref_lerp_tag( const idt3_renderer_t *renderer, orientation_t *tag, int handle, int startFrame, int endFrame, float frac, const char *tagName );
extern void idt3_rs_ref_model_bounds( const idt3_renderer_t *renderer, int handle, float *mins, float *maxs );

static idt3_renderer_t *s_renderer = NULL;
static qboolean s_gl_ready = qfalse;
static qboolean s_cmds_registered = qfalse;

/* Host callbacks called from binder/src/preview/mod.rs */
void idt3_c_ref_log( int level, const char *msg ) {
	int p = ( level == 1 ) ? PRINT_DEVELOPER : ( level == 2 ) ? PRINT_WARNING : PRINT_ALL;
	ri.Printf( p, "%s", msg );
}

int idt3_c_ref_ms( void ) {
	return ri.Milliseconds();
}

int idt3_c_ref_read_file( const char *path, void **out_buf ) {
	// FS_ReadFile raises a fatal error on an empty name, which would longjmp
	// across the Rust frames that asked (a material can name an empty map).
	if ( !path || !path[0] ) {
		if ( out_buf ) {
			*out_buf = NULL;
		}
		return -1;
	}
	return (int)ri.FS_ReadFile( path, out_buf );
}

void idt3_c_ref_free_file( void *buf ) {
	ri.FS_FreeFile( buf );
}

int idt3_c_ref_file_exists( const char *path ) {
	return ri.FS_FileExists( path ) ? 1 : 0;
}

char **idt3_c_ref_list_files( const char *dir, const char *ext, int *count ) {
	return ri.FS_ListFiles( dir, ext, count );
}

void idt3_c_ref_free_file_list( char **list ) {
	ri.FS_FreeFileList( list );
}

void idt3_c_ref_write_file( const char *path, const byte *data, int size ) {
	ri.FS_WriteFile( path, data, size );
}

int idt3_c_ref_cin_play( const char *name ) {
	return ri.CIN_PlayCinematic( name, 0, 0, 256, 256, ( CIN_loop | CIN_silent | CIN_shader ) );
}

void idt3_c_ref_cin_run( int handle ) {
	ri.CIN_RunCinematic( handle );
}

void idt3_c_ref_cin_upload( int handle ) {
	ri.CIN_UploadCinematic( handle );
}

void idt3_c_ref_save_jpeg( const char *path, int quality, int width, int height, const byte *rgb ) {
	RE_SaveJPG( (char *)path, quality, width, height, (byte *)rgb, 0 );
}

size_t idt3_c_ref_encode_jpeg( byte *out_buf, size_t out_cap, int quality, int width, int height, const byte *rgb ) {
	return RE_SaveJPGToBuffer( out_buf, out_cap, quality, width, height, (byte *)rgb, 0 );
}

void idt3_c_ref_write_avi( const byte *data, int size ) {
	ri.CL_WriteAVIVideoFrame( data, size );
}

void idt3_c_ref_perf_mark( const char *name ) {
#ifdef __EMSCRIPTEN__
	EM_ASM({ if (typeof performance !== 'undefined' && performance.mark) performance.mark(UTF8ToString($0)); }, name);
#else
	(void)name;
#endif
}

double idt3_c_ref_now_ms( void ) {
	/* clock_gettime, not EM_ASM_DOUBLE/performance.now: the
	   double-returning asm-const would add an
	   _emscripten_asm_const_double host import (artifact
	   guardrails keep rust/wasm-imports.txt exact), while
	   _clock_time_get is already imported. Same pattern as
	   rewrite_now_ms in qcommon/common.c. */
	struct timespec ts;
	clock_gettime( CLOCK_MONOTONIC, &ts );
	return ts.tv_sec * 1000.0 + ts.tv_nsec / 1000000.0;
}

void idt3_c_ref_swap( void ) {
	GLimp_EndFrame();
}

void idt3_c_ref_set_gamma( const byte *ramp ) {
	GLimp_SetGamma( (byte *)ramp, (byte *)ramp, (byte *)ramp );
}

int idt3_c_ref_low_mem( void ) {
	return ri.Sys_LowPhysicalMemory() ? 1 : 0;
}

int idt3_c_ref_rand( void ) {
	return rand();
}

int idt3_c_ref_rand_max( void ) {
	return RAND_MAX;
}

static void RaiseFault( const idt3_ref_fault_t *fault ) {
	if ( fault->has_fault ) {
		ri.Error( fault->fatal ? ERR_FATAL : ERR_DROP, "%s", fault->message );
	}
}

/* Video mode table required by sdl_glimp.c */
typedef struct {
	const char *description;
	int width, height;
	float pixelAspect;
} vidmode_t;

static const vidmode_t r_vidModes[] = {
	{ "Mode  0: 320x240",        320,  240, 1.0f },
	{ "Mode  1: 400x300",        400,  300, 1.0f },
	{ "Mode  2: 512x384",        512,  384, 1.0f },
	{ "Mode  3: 640x480",        640,  480, 1.0f },
	{ "Mode  4: 800x600",        800,  600, 1.0f },
	{ "Mode  5: 960x720",        960,  720, 1.0f },
	{ "Mode  6: 1024x768",      1024,  768, 1.0f },
	{ "Mode  7: 1152x864",      1152,  864, 1.0f },
	{ "Mode  8: 1280x1024",     1280, 1024, 1.0f },
	{ "Mode  9: 1600x1200",     1600, 1200, 1.0f },
	{ "Mode 10: 2048x1536",     2048, 1536, 1.0f },
	{ "Mode 11: 856x480 (wide)", 856,  480, 1.0f }
};

qboolean R_GetModeInfo( int *width, int *height, float *windowAspect, int mode ) {
	float pixelAspect;

	if ( mode < -1 || mode >= (int)ARRAY_LEN( r_vidModes ) ) {
		return qfalse;
	}
	if ( mode == -1 ) {
		*width = r_customwidth->integer;
		*height = r_customheight->integer;
		pixelAspect = r_customPixelAspect->value;
	} else {
		*width = r_vidModes[mode].width;
		*height = r_vidModes[mode].height;
		pixelAspect = r_vidModes[mode].pixelAspect;
	}
	*windowAspect = (float)*width / ( *height * pixelAspect );
	return qtrue;
}

static void SnapshotConfig( idt3_ref_cfg_t *cfg ) {
	Com_Memset( cfg, 0, sizeof( *cfg ) );
	cfg->vid_width = glConfig.vidWidth;
	cfg->vid_height = glConfig.vidHeight;
	cfg->device_supports_gamma = glConfig.deviceSupportsGamma ? 1 : 0;
	cfg->overbright_bits = r_overBrightBits->integer;
	cfg->map_overbright_bits = r_mapOverBrightBits->integer;
	cfg->gamma = r_gamma->value;
	cfg->intensity = r_intensity->value;
	cfg->picmip = r_picmip->integer;
	cfg->round_images_down = r_roundImagesDown->integer;
	cfg->color_mip_levels = r_colorMipLevels->integer;
	cfg->max_anisotropy = textureFilterAnisotropic ? (int)Com_Clamp( 1, maxAnisotropy, r_ext_max_anisotropy->integer ) : 0;
	cfg->detail_textures = r_detailTextures->integer;
	cfg->vertex_light = r_vertexLight->integer;
	cfg->ui_fullscreen = r_uiFullScreen->integer;
	cfg->normal_mapping = r_normalMapping->integer;
	cfg->specular_mapping = r_specularMapping->integer;
	cfg->deluxe_mapping = r_deluxeMapping->integer;
	cfg->merge_lightmaps = r_mergeLightmaps->integer;
	cfg->sunlight_mode = r_sunlightMode->integer;
	cfg->print_shaders = r_printShaders->integer;
	cfg->gen_normal_maps = r_genNormalMaps->integer;
	cfg->clear = r_clear->integer;
	cfg->finish = r_finish->integer;
	cfg->offset_factor = r_offsetFactor->value;
	cfg->offset_units = r_offsetUnits->value;
	cfg->screenshot_jpeg_quality = r_screenshotJpegQuality->integer;
	cfg->avi_motion_jpeg_quality = r_aviMotionJpegQuality->integer;
	cfg->in_game_video = r_inGameVideo->integer;
	cfg->subdivisions = r_subdivisions->value;
	cfg->lod_curve_error = r_lodCurveError->value;
	cfg->lod_bias = r_lodbias->integer;
	cfg->lod_scale = r_lodscale->value;
	cfg->znear = r_znear->value;
	cfg->zproj = r_zproj->value;
	cfg->fastsky = r_fastsky->integer;
	cfg->draw_sun = r_drawSun->integer;
	cfg->dynamic_light = r_dynamiclight->integer;
	cfg->dlight_backs = r_dlightBacks->integer;
	cfg->face_plane_cull = r_facePlaneCull->integer;
	cfg->draw_world = r_drawworld->integer;
	cfg->draw_entities = r_drawentities->integer;
	cfg->no_curves = r_nocurves->integer;
	cfg->lightmap_only = r_lightmap->integer;
	cfg->portal_only = r_portalOnly->integer;
	cfg->no_portals = r_noportals->integer;
	cfg->no_cull = r_nocull->integer;
	cfg->no_vis = r_novis->integer;
	cfg->lock_pvs = r_lockpvs->integer;
	cfg->ambient_scale = r_ambientScale->value;
	cfg->directed_scale = r_directedScale->value;
	cfg->rail_width = r_railWidth->value;
	cfg->rail_core_width = r_railCoreWidth->value;
	cfg->rail_segment_length = r_railSegmentLength->value;
	cfg->shadows = r_shadows->integer;
	cfg->fullbright = r_fullbright->integer;
	cfg->single_shader = r_singleShader->integer;
	cfg->greyscale = Com_Clamp( 0.0f, 1.0f, r_greyscale->value );
	cfg->base_normal_x = r_baseNormalX->value;
	cfg->base_normal_y = r_baseNormalY->value;
	cfg->base_parallax = r_baseParallax->value;
	cfg->base_specular = r_baseSpecular->value;
	cfg->base_gloss = r_baseGloss->value;
	cfg->pbr = r_pbr->integer;
	cfg->parallax_mapping = r_parallaxMapping->integer;
	cfg->marks_on_triangle_meshes = r_marksOnTriangleMeshes->integer;
	cfg->perf_counters = r_perfCounters->integer;
	Q_strncpyz( cfg->texture_mode, r_textureMode->string, sizeof( cfg->texture_mode ) );
}

static void Cmd_ModeList_f( void ) {
	int i;
	ri.Printf( PRINT_ALL, "\n" );
	for ( i = 0; i < (int)ARRAY_LEN( r_vidModes ); i++ ) {
		ri.Printf( PRINT_ALL, "%s\n", r_vidModes[i].description );
	}
	ri.Printf( PRINT_ALL, "\n" );
}

static void Cmd_GfxInfo_f( void ) {
	int ob = s_renderer ? idt3_rs_ref_overbright_bits( s_renderer ) : 0;
	ri.Printf( PRINT_ALL, "\nGL_VENDOR: %s\n", glConfig.vendor_string );
	ri.Printf( PRINT_ALL, "GL_RENDERER: %s\n", glConfig.renderer_string );
	ri.Printf( PRINT_ALL, "GL_VERSION: %s\n", glConfig.version_string );
	ri.Printf( PRINT_ALL, "GL_MAX_TEXTURE_SIZE: %d\n", glConfig.maxTextureSize );
	ri.Printf( PRINT_ALL, "GL_MAX_TEXTURE_IMAGE_UNITS: %d\n", glConfig.numTextureUnits );
	ri.Printf( PRINT_ALL, "GAMMA: %s w/ %d overbright bits\n",
		glConfig.deviceSupportsGamma ? "hardware" : "software", ob );
	ri.Printf( PRINT_ALL, "renderer: rust-webgl2\n" );
}

static void Cmd_ImageList_f( void ) {
	if ( s_renderer ) {
		idt3_rs_ref_list_images( s_renderer );
	}
}

static void Cmd_ShaderList_f( void ) {
	if ( s_renderer ) {
		idt3_rs_ref_list_shaders( s_renderer, ri.Cmd_Argc() > 1 ? 1 : 0 );
	}
}

static void Cmd_Screenshot_f( void ) {
	if ( s_renderer ) {
		const char *arg = ( ri.Cmd_Argc() >= 2 ) ? ri.Cmd_Argv( 1 ) : "";
		idt3_rs_ref_queue_screenshot( s_renderer, arg, 0 );
	}
}

static void Cmd_ScreenshotJPEG_f( void ) {
	if ( s_renderer ) {
		const char *arg = ( ri.Cmd_Argc() >= 2 ) ? ri.Cmd_Argv( 1 ) : "";
		idt3_rs_ref_queue_screenshot( s_renderer, arg, 1 );
	}
}

static void RegisterCvarsAndCommands( void ) {
	r_allowExtensions = ri.Cvar_Get( "r_allowExtensions", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_compressed_textures = ri.Cvar_Get( "r_ext_compressed_textures", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_multitexture = ri.Cvar_Get( "r_ext_multitexture", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_compiled_vertex_array = ri.Cvar_Get( "r_ext_compiled_vertex_array", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_texture_env_add = ri.Cvar_Get( "r_ext_texture_env_add", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_texture_filter_anisotropic = ri.Cvar_Get( "r_ext_texture_filter_anisotropic", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_max_anisotropy = ri.Cvar_Get( "r_ext_max_anisotropy", "2", CVAR_ARCHIVE | CVAR_LATCH );

	r_picmip = ri.Cvar_Get( "r_picmip", "1", CVAR_ARCHIVE | CVAR_LATCH );
	ri.Cvar_CheckRange( r_picmip, 0, 16, qtrue );
	r_roundImagesDown = ri.Cvar_Get( "r_roundImagesDown", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_colorMipLevels = ri.Cvar_Get( "r_colorMipLevels", "0", CVAR_LATCH );
	r_detailTextures = ri.Cvar_Get( "r_detailtextures", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_texturebits = ri.Cvar_Get( "r_texturebits", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_colorbits = ri.Cvar_Get( "r_colorbits", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_stencilbits = ri.Cvar_Get( "r_stencilbits", "8", CVAR_ARCHIVE | CVAR_LATCH );
	r_depthbits = ri.Cvar_Get( "r_depthbits", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_ext_multisample = ri.Cvar_Get( "r_ext_multisample", "0", CVAR_ARCHIVE | CVAR_LATCH );
	ri.Cvar_CheckRange( r_ext_multisample, 0, 4, qtrue );
	r_overBrightBits = ri.Cvar_Get( "r_overBrightBits", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_ignorehwgamma = ri.Cvar_Get( "r_ignorehwgamma", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_mode = ri.Cvar_Get( "r_mode", "-2", CVAR_ARCHIVE | CVAR_LATCH );
	r_fullscreen = ri.Cvar_Get( "r_fullscreen", "1", CVAR_ARCHIVE );
	r_noborder = ri.Cvar_Get( "r_noborder", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_customwidth = ri.Cvar_Get( "r_customwidth", "1600", CVAR_ARCHIVE | CVAR_LATCH );
	r_customheight = ri.Cvar_Get( "r_customheight", "1024", CVAR_ARCHIVE | CVAR_LATCH );
	r_customPixelAspect = ri.Cvar_Get( "r_customPixelAspect", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_vertexLight = ri.Cvar_Get( "r_vertexLight", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_uiFullScreen = ri.Cvar_Get( "r_uifullscreen", "0", 0 );
	r_subdivisions = ri.Cvar_Get( "r_subdivisions", "4", CVAR_ARCHIVE | CVAR_LATCH );
	r_stereoEnabled = ri.Cvar_Get( "r_stereoEnabled", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_greyscale = ri.Cvar_Get( "r_greyscale", "0", CVAR_ARCHIVE | CVAR_LATCH );
	ri.Cvar_CheckRange( r_greyscale, 0, 1, qfalse );

	(void)ri.Cvar_Get( "r_hdr", "1", CVAR_ARCHIVE | CVAR_LATCH );
	(void)ri.Cvar_Get( "r_postProcess", "1", CVAR_ARCHIVE );
	(void)ri.Cvar_Get( "r_toneMap", "1", CVAR_ARCHIVE );
	r_normalMapping = ri.Cvar_Get( "r_normalMapping", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_specularMapping = ri.Cvar_Get( "r_specularMapping", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_deluxeMapping = ri.Cvar_Get( "r_deluxeMapping", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_parallaxMapping = ri.Cvar_Get( "r_parallaxMapping", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_marksOnTriangleMeshes = ri.Cvar_Get( "r_marksOnTriangleMeshes", "0", CVAR_ARCHIVE );
	/* idtech3-wasm: GPU counters + phase marks gate, off in the
	   product; measurement runs set r_perfCounters 1 (docs/perf.md) */
	r_perfCounters = ri.Cvar_Get( "r_perfCounters", "0", 0 );
	r_pbr = ri.Cvar_Get( "r_pbr", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_baseNormalX = ri.Cvar_Get( "r_baseNormalX", "1.0", CVAR_ARCHIVE | CVAR_LATCH );
	r_baseNormalY = ri.Cvar_Get( "r_baseNormalY", "1.0", CVAR_ARCHIVE | CVAR_LATCH );
	r_baseParallax = ri.Cvar_Get( "r_baseParallax", "0.05", CVAR_ARCHIVE | CVAR_LATCH );
	r_baseSpecular = ri.Cvar_Get( "r_baseSpecular", "0.04", CVAR_ARCHIVE | CVAR_LATCH );
	r_baseGloss = ri.Cvar_Get( "r_baseGloss", "0.3", CVAR_ARCHIVE | CVAR_LATCH );
	r_mergeLightmaps = ri.Cvar_Get( "r_mergeLightmaps", "1", CVAR_ARCHIVE | CVAR_LATCH );
	r_genNormalMaps = ri.Cvar_Get( "r_genNormalMaps", "0", CVAR_ARCHIVE | CVAR_LATCH );
	r_sunlightMode = ri.Cvar_Get( "r_sunlightMode", "1", CVAR_ARCHIVE | CVAR_LATCH );

	r_displayRefresh = ri.Cvar_Get( "r_displayRefresh", "0", CVAR_LATCH );
	ri.Cvar_CheckRange( r_displayRefresh, 0, 200, qtrue );
	r_fullbright = ri.Cvar_Get( "r_fullbright", "0", CVAR_LATCH | CVAR_CHEAT );
	r_mapOverBrightBits = ri.Cvar_Get( "r_mapOverBrightBits", "2", CVAR_LATCH );
	r_intensity = ri.Cvar_Get( "r_intensity", "1", CVAR_LATCH );
	r_singleShader = ri.Cvar_Get( "r_singleShader", "0", CVAR_CHEAT | CVAR_LATCH );

	r_lodCurveError = ri.Cvar_Get( "r_lodCurveError", "250", CVAR_ARCHIVE | CVAR_CHEAT );
	r_lodbias = ri.Cvar_Get( "r_lodbias", "0", CVAR_ARCHIVE );
	(void)ri.Cvar_Get( "r_flares", "0", CVAR_ARCHIVE );
	r_znear = ri.Cvar_Get( "r_znear", "4", CVAR_CHEAT );
	ri.Cvar_CheckRange( r_znear, 0.001f, 200, qfalse );
	r_zproj = ri.Cvar_Get( "r_zproj", "64", CVAR_ARCHIVE );
	r_fastsky = ri.Cvar_Get( "r_fastsky", "0", CVAR_ARCHIVE );
	r_inGameVideo = ri.Cvar_Get( "r_inGameVideo", "1", CVAR_ARCHIVE );
	r_drawSun = ri.Cvar_Get( "r_drawSun", "0", CVAR_ARCHIVE );
	r_dynamiclight = ri.Cvar_Get( "r_dynamiclight", "1", CVAR_ARCHIVE );
	r_dlightBacks = ri.Cvar_Get( "r_dlightBacks", "1", CVAR_ARCHIVE );
	r_finish = ri.Cvar_Get( "r_finish", "0", CVAR_ARCHIVE );
	r_textureMode = ri.Cvar_Get( "r_textureMode", "GL_LINEAR_MIPMAP_LINEAR", CVAR_ARCHIVE );
#ifdef __EMSCRIPTEN__
	r_swapInterval = ri.Cvar_Get( "r_swapInterval", "1", CVAR_ARCHIVE | CVAR_LATCH );
#else
	r_swapInterval = ri.Cvar_Get( "r_swapInterval", "0", CVAR_ARCHIVE | CVAR_LATCH );
#endif
	r_gamma = ri.Cvar_Get( "r_gamma", "1", CVAR_ARCHIVE );
	r_facePlaneCull = ri.Cvar_Get( "r_facePlaneCull", "1", CVAR_ARCHIVE );
	r_railWidth = ri.Cvar_Get( "r_railWidth", "16", CVAR_ARCHIVE );
	r_railCoreWidth = ri.Cvar_Get( "r_railCoreWidth", "6", CVAR_ARCHIVE );
	r_railSegmentLength = ri.Cvar_Get( "r_railSegmentLength", "32", CVAR_ARCHIVE );
	r_ambientScale = ri.Cvar_Get( "r_ambientScale", "0.6", CVAR_CHEAT );
	r_directedScale = ri.Cvar_Get( "r_directedScale", "1", CVAR_CHEAT );
	r_printShaders = ri.Cvar_Get( "r_printShaders", "0", 0 );
	r_saveFontData = ri.Cvar_Get( "r_saveFontData", "0", 0 );
	r_nocurves = ri.Cvar_Get( "r_nocurves", "0", CVAR_CHEAT );
	r_drawworld = ri.Cvar_Get( "r_drawworld", "1", CVAR_CHEAT );
	r_lightmap = ri.Cvar_Get( "r_lightmap", "0", 0 );
	r_portalOnly = ri.Cvar_Get( "r_portalOnly", "0", CVAR_CHEAT );
	r_lodscale = ri.Cvar_Get( "r_lodscale", "5", CVAR_CHEAT );
	r_drawentities = ri.Cvar_Get( "r_drawentities", "1", CVAR_CHEAT );
	r_nocull = ri.Cvar_Get( "r_nocull", "0", CVAR_CHEAT );
	r_novis = ri.Cvar_Get( "r_novis", "0", CVAR_CHEAT );
	r_clear = ri.Cvar_Get( "r_clear", "0", CVAR_CHEAT );
	r_offsetFactor = ri.Cvar_Get( "r_offsetfactor", "-1", CVAR_CHEAT );
	r_offsetUnits = ri.Cvar_Get( "r_offsetunits", "-2", CVAR_CHEAT );
	r_drawBuffer = ri.Cvar_Get( "r_drawBuffer", "GL_BACK", CVAR_CHEAT );
	r_lockpvs = ri.Cvar_Get( "r_lockpvs", "0", CVAR_CHEAT );
	r_noportals = ri.Cvar_Get( "r_noportals", "0", CVAR_CHEAT );
	r_shadows = ri.Cvar_Get( "cg_shadows", "1", 0 );
	r_aviMotionJpegQuality = ri.Cvar_Get( "r_aviMotionJpegQuality", "90", CVAR_ARCHIVE );
	r_screenshotJpegQuality = ri.Cvar_Get( "r_screenshotJpegQuality", "90", CVAR_ARCHIVE );

	if ( !s_cmds_registered ) {
		ri.Cmd_AddCommand( "imagelist", Cmd_ImageList_f );
		ri.Cmd_AddCommand( "shaderlist", Cmd_ShaderList_f );
		ri.Cmd_AddCommand( "modelist", Cmd_ModeList_f );
		ri.Cmd_AddCommand( "screenshot", Cmd_Screenshot_f );
		ri.Cmd_AddCommand( "screenshotJPEG", Cmd_ScreenshotJPEG_f );
		ri.Cmd_AddCommand( "gfxinfo", Cmd_GfxInfo_f );
		ri.Cmd_AddCommand( "minimize", GLimp_Minimize );
		s_cmds_registered = qtrue;
	}
}

static void EnsureInitialized( void ) {
	idt3_ref_cfg_t cfg;
	idt3_ref_fault_t fault = { 0 };

	if ( s_renderer ) {
		return;
	}

	ri.Printf( PRINT_ALL, "----- R_Init (rust-webgl2) -----\n" );

	if ( sizeof( glconfig_t ) != 11332 ) {
		ri.Error( ERR_FATAL, "Mod ABI incompatible: sizeof(glconfig_t) == %u != 11332",
			(unsigned int)sizeof( glconfig_t ) );
	}

	RegisterCvarsAndCommands();

	if ( !s_gl_ready ) {
		GLint maxTex = 2048, maxUnits = 16;
		GLimp_Init( qfalse );
		glGetIntegerv( GL_MAX_TEXTURE_SIZE, &maxTex );
		glGetIntegerv( GL_MAX_TEXTURE_IMAGE_UNITS, &maxUnits );
		glConfig.maxTextureSize = (int)maxTex;
		glConfig.numTextureUnits = (int)maxUnits;
		s_gl_ready = qtrue;
	}

	if ( r_intensity->value <= 1.0f ) {
		ri.Cvar_Set( "r_intensity", "1" );
	}
	if ( r_gamma->value < 0.5f ) {
		ri.Cvar_Set( "r_gamma", "0.5" );
	} else if ( r_gamma->value > 3.0f ) {
		ri.Cvar_Set( "r_gamma", "3.0" );
	}

	SnapshotConfig( &cfg );
	s_renderer = idt3_rs_ref_open( &cfg, &fault );
	RaiseFault( &fault );

	Cmd_GfxInfo_f();
	ri.Printf( PRINT_ALL, "----- finished R_Init (rust-webgl2) -----\n" );
}

/* refexport_t implementation */
static void RS_Shutdown( qboolean destroyWindow ) {
	ri.Printf( PRINT_ALL, "RE_Shutdown( %i )\n", destroyWindow );

	if ( s_cmds_registered ) {
		ri.Cmd_RemoveCommand( "imagelist" );
		ri.Cmd_RemoveCommand( "shaderlist" );
		ri.Cmd_RemoveCommand( "modelist" );
		ri.Cmd_RemoveCommand( "screenshot" );
		ri.Cmd_RemoveCommand( "screenshotJPEG" );
		ri.Cmd_RemoveCommand( "gfxinfo" );
		ri.Cmd_RemoveCommand( "minimize" );
		s_cmds_registered = qfalse;
	}

	if ( s_renderer ) {
		idt3_rs_ref_shutdown( s_renderer );
		s_renderer = NULL;
	}

	if ( destroyWindow && s_gl_ready ) {
		GLimp_Shutdown();
		Com_Memset( &glConfig, 0, sizeof( glConfig ) );
		textureFilterAnisotropic = qfalse;
		maxAnisotropy = 0;
		displayAspect = 0.0f;
		haveClampToEdge = qfalse;
		s_gl_ready = qfalse;
	}
}

static void RS_BeginRegistration( glconfig_t *glconfigOut ) {
	EnsureInitialized();
	*glconfigOut = glConfig;
}

static qhandle_t RS_RegisterModel( const char *name ) {
	if ( !s_renderer || !name ) {
		return 0;
	}
	return idt3_rs_ref_register_model( s_renderer, name );
}

static qhandle_t RS_RegisterSkin( const char *name ) {
	if ( !s_renderer || !name ) {
		return 0;
	}
	return idt3_rs_ref_register_skin( s_renderer, name );
}

static qhandle_t RS_RegisterShader( const char *name ) {
	idt3_ref_fault_t fault = { 0 };
	int h;
	if ( !s_renderer || !name ) {
		return 0;
	}
	h = idt3_rs_ref_register_shader( s_renderer, name, 1, &fault );
	RaiseFault( &fault );
	return h;
}

static qhandle_t RS_RegisterShaderNoMip( const char *name ) {
	idt3_ref_fault_t fault = { 0 };
	int h;
	if ( !s_renderer || !name ) {
		return 0;
	}
	h = idt3_rs_ref_register_shader( s_renderer, name, 0, &fault );
	RaiseFault( &fault );
	return h;
}

static void RS_LoadWorld( const char *name ) {
	idt3_ref_cfg_t cfg;
	idt3_ref_fault_t fault = { 0 };
	if ( !s_renderer || !name ) {
		return;
	}
	SnapshotConfig( &cfg );
	idt3_rs_ref_sync_config( s_renderer, &cfg );
	idt3_rs_ref_load_world( s_renderer, name, &fault );
	RaiseFault( &fault );
}

static void RS_SetWorldVisData( const byte *vis ) {
	if ( s_renderer ) {
		/* C passes a raw pointer without length; clearing or deferring is safe. */
		idt3_rs_ref_set_vis_data( s_renderer, vis, 0 );
	}
}

static void RS_EndRegistration( void ) {
	if ( s_renderer ) {
		idt3_rs_ref_end_registration( s_renderer );
	}
}

static void RS_ClearScene( void ) {
	if ( s_renderer ) {
		idt3_rs_ref_clear_scene( s_renderer );
	}
}

static void RS_AddRefEntityToScene( const refEntity_t *re ) {
	if ( !s_renderer || !re ) {
		return;
	}
	if ( (int)re->reType < 0 || re->reType >= RT_MAX_REF_ENTITY_TYPE ) {
		ri.Error( ERR_DROP, "RE_AddRefEntityToScene: bad reType %i", re->reType );
	}
	idt3_rs_ref_add_entity( s_renderer, re );
}

static void RS_AddPolyToScene( qhandle_t hShader, int numVerts, const polyVert_t *verts, int num ) {
	if ( s_renderer && verts && numVerts >= 3 && num > 0 ) {
		idt3_rs_ref_add_poly( s_renderer, hShader, numVerts, verts, num );
	}
}

static int RS_LightForPoint( vec3_t point, vec3_t ambientLight, vec3_t directedLight, vec3_t lightDir ) {
	if ( !s_renderer ) {
		return qfalse;
	}
	return idt3_rs_ref_light_for_point( s_renderer, point, ambientLight, directedLight, lightDir ) ? qtrue : qfalse;
}

static void RS_AddLightToScene( const vec3_t org, float intensity, float r, float g, float b ) {
	if ( s_renderer && org ) {
		idt3_rs_ref_add_light( s_renderer, org, intensity, r, g, b, 0 );
	}
}

static void RS_AddAdditiveLightToScene( const vec3_t org, float intensity, float r, float g, float b ) {
	if ( s_renderer && org ) {
		idt3_rs_ref_add_light( s_renderer, org, intensity, r, g, b, 1 );
	}
}

static void RS_RenderScene( const refdef_t *fd ) {
	idt3_ref_cfg_t cfg;
	idt3_ref_fault_t fault = { 0 };
	if ( !s_renderer || !fd ) {
		return;
	}
	SnapshotConfig( &cfg );
	idt3_rs_ref_sync_config( s_renderer, &cfg );
	idt3_rs_ref_render_scene( s_renderer, fd, &fault );
	RaiseFault( &fault );
}

static void RS_SetColor( const float *rgba ) {
	if ( s_renderer ) {
		idt3_rs_ref_set_color( s_renderer, rgba );
	}
}

static void RS_DrawStretchPic( float x, float y, float w, float h, float s1, float t1, float s2, float t2, qhandle_t hShader ) {
	if ( s_renderer ) {
		idt3_rs_ref_stretch_pic( s_renderer, x, y, w, h, s1, t1, s2, t2, hShader );
	}
}

static void RS_DrawStretchRaw( int x, int y, int w, int h, int cols, int rows, const byte *data, int client, qboolean dirty ) {
	idt3_ref_fault_t fault = { 0 };
	if ( !s_renderer ) {
		return;
	}
	idt3_rs_ref_stretch_raw( s_renderer, x, y, w, h, cols, rows, data, client, dirty ? 1 : 0, &fault );
	RaiseFault( &fault );
}

static void RS_UploadCinematic( int w, int h, int cols, int rows, const byte *data, int client, qboolean dirty ) {
	(void)w;
	(void)h;
	if ( s_renderer ) {
		idt3_rs_ref_upload_cinematic( s_renderer, cols, rows, data, client, dirty ? 1 : 0 );
	}
}

static void RS_BeginFrame( stereoFrame_t stereoFrame ) {
	idt3_ref_cfg_t cfg;
	(void)stereoFrame;
	if ( !s_renderer ) {
		return;
	}
	if ( r_gamma->modified ) {
		r_gamma->modified = qfalse;
	}
	if ( r_textureMode->modified ) {
		r_textureMode->modified = qfalse;
	}
	SnapshotConfig( &cfg );
	idt3_rs_ref_sync_config( s_renderer, &cfg );
	idt3_rs_ref_begin_frame( s_renderer );
}

static void RS_EndFrame( int *frontEndMsec, int *backEndMsec ) {
	if ( !s_renderer ) {
		return;
	}
	idt3_rs_ref_end_frame( s_renderer );
	if ( frontEndMsec ) {
		*frontEndMsec = 0;
	}
	if ( backEndMsec ) {
		*backEndMsec = 0;
	}
}

static int RS_MarkFragments( int numPoints, const vec3_t *points, const vec3_t projection,
	int maxPoints, vec3_t pointBuffer, int maxFragments, markFragment_t *fragmentBuffer ) {
	if ( !s_renderer ) {
		return 0;
	}
	return idt3_rs_ref_mark_fragments( s_renderer, numPoints, points, projection,
		maxPoints, pointBuffer, maxFragments, fragmentBuffer );
}

static int RS_LerpTag( orientation_t *tag, qhandle_t model, int startFrame, int endFrame,
	float frac, const char *tagName ) {
	if ( !s_renderer || !tag ) {
		if ( tag ) {
			AxisClear( tag->axis );
			VectorClear( tag->origin );
		}
		return qfalse;
	}
	return idt3_rs_ref_lerp_tag( s_renderer, tag, model, startFrame, endFrame, frac, tagName ) ? qtrue : qfalse;
}

static void RS_ModelBounds( qhandle_t model, vec3_t mins, vec3_t maxs ) {
	if ( !s_renderer ) {
		VectorClear( mins );
		VectorClear( maxs );
		return;
	}
	idt3_rs_ref_model_bounds( s_renderer, model, mins, maxs );
}

static void RS_RegisterFont( const char *fontName, int pointSize, fontInfo_t *font ) {
	if ( s_renderer ) {
		idt3_rs_ref_register_font( s_renderer, fontName, pointSize, font );
	}
}

static void RS_RemapShader( const char *oldShader, const char *newShader, const char *offsetTime ) {
	idt3_ref_fault_t fault = { 0 };
	if ( !s_renderer ) {
		return;
	}
	idt3_rs_ref_remap_shader( s_renderer, oldShader, newShader, offsetTime, &fault );
	RaiseFault( &fault );
}

static qboolean RS_GetEntityToken( char *buffer, int size ) {
	if ( !s_renderer || !buffer || size <= 0 ) {
		if ( buffer && size > 0 ) {
			buffer[0] = '\0';
		}
		return qfalse;
	}
	return idt3_rs_ref_entity_token( s_renderer, buffer, size ) ? qtrue : qfalse;
}

static void RS_TakeVideoFrame( int h, int w, byte *captureBuffer, byte *encodeBuffer, qboolean motionJpeg ) {
	(void)captureBuffer;
	(void)encodeBuffer;
	if ( s_renderer ) {
		idt3_rs_ref_take_video_frame( s_renderer, w, h, motionJpeg ? 1 : 0 );
	}
}

#ifdef USE_RENDERER_DLOPEN
Q_EXPORT refexport_t *QDECL GetRefAPI( int apiVersion, refimport_t *rimp ) {
#else
refexport_t *GetRefAPI( int apiVersion, refimport_t *rimp ) {
#endif
	static refexport_t re;

	ri = *rimp;
	Com_Memset( &re, 0, sizeof( re ) );

	if ( apiVersion != REF_API_VERSION ) {
		ri.Printf( PRINT_ALL, "Mismatched REF_API_VERSION: expected %i, got %i\n",
			REF_API_VERSION, apiVersion );
		return NULL;
	}

	re.Shutdown = RS_Shutdown;
	re.BeginRegistration = RS_BeginRegistration;
	re.RegisterModel = RS_RegisterModel;
	re.RegisterSkin = RS_RegisterSkin;
	re.RegisterShader = RS_RegisterShader;
	re.RegisterShaderNoMip = RS_RegisterShaderNoMip;
	re.LoadWorld = RS_LoadWorld;
	re.SetWorldVisData = RS_SetWorldVisData;
	re.EndRegistration = RS_EndRegistration;
	re.ClearScene = RS_ClearScene;
	re.AddRefEntityToScene = RS_AddRefEntityToScene;
	re.AddPolyToScene = RS_AddPolyToScene;
	re.LightForPoint = RS_LightForPoint;
	re.AddLightToScene = RS_AddLightToScene;
	re.AddAdditiveLightToScene = RS_AddAdditiveLightToScene;
	re.RenderScene = RS_RenderScene;
	re.SetColor = RS_SetColor;
	re.DrawStretchPic = RS_DrawStretchPic;
	re.DrawStretchRaw = RS_DrawStretchRaw;
	re.UploadCinematic = RS_UploadCinematic;
	re.BeginFrame = RS_BeginFrame;
	re.EndFrame = RS_EndFrame;
	re.MarkFragments = RS_MarkFragments;
	re.LerpTag = RS_LerpTag;
	re.ModelBounds = RS_ModelBounds;
	re.RegisterFont = RS_RegisterFont;
	re.RemapShader = RS_RemapShader;
	re.GetEntityToken = RS_GetEntityToken;
	re.inPVS = NULL;
	re.TakeVideoFrame = RS_TakeVideoFrame;

	return &re;
}
