/*
 * idtech3-wasm: the Rust collision world (rust/collision) as C sees it.
 * The other side is binder/src/collision.rs; keep the two in step.
 */
#ifndef CM_RUST_H
#define CM_RUST_H

#include <stddef.h>
#include <stdint.h>
#include "q_shared.h"
#include "qcommon.h"

typedef struct idt3_cm_world_s idt3_cm_world_t;

typedef struct {
	uint32_t	traces;
	uint32_t	brush_traces;
	uint32_t	patch_traces;
	uint32_t	point_lookups;
} idt3_cm_effort_t;

typedef struct {
	int32_t		code;
	int32_t		a;
	int32_t		b;
	int32_t		c;
} idt3_cm_error_t;

typedef struct {
	int32_t		no_curves;
	int32_t		point_curve_clip;
	int32_t		record_debug;
} idt3_cm_rules_t;

typedef struct {
	int32_t		color;
	int32_t		num_points;
	const float	*points;
} idt3_cm_debug_poly_t;

_Static_assert( sizeof( cplane_t ) == 20
	&& offsetof( cplane_t, dist ) == 12
	&& offsetof( cplane_t, type ) == 16
	&& offsetof( cplane_t, signbits ) == 17,
	"CPlane in binder/src/collision.rs" );
_Static_assert( sizeof( trace_t ) == 56
	&& offsetof( trace_t, endpos ) == 12
	&& offsetof( trace_t, plane ) == 24
	&& offsetof( trace_t, surfaceFlags ) == 44
	&& offsetof( trace_t, contents ) == 48
	&& offsetof( trace_t, entityNum ) == 52,
	"CTrace in binder/src/collision.rs" );
_Static_assert( sizeof( idt3_cm_effort_t ) == 16
	&& offsetof( idt3_cm_effort_t, point_lookups ) == 12,
	"CEffort in binder/src/collision.rs" );
_Static_assert( sizeof( idt3_cm_error_t ) == 16
	&& offsetof( idt3_cm_error_t, c ) == 12,
	"CMError in binder/src/collision.rs" );
_Static_assert( sizeof( idt3_cm_rules_t ) == 12
	&& offsetof( idt3_cm_rules_t, record_debug ) == 8,
	"CMRules in binder/src/collision.rs" );
_Static_assert( sizeof( idt3_cm_debug_poly_t ) == 12
	&& offsetof( idt3_cm_debug_poly_t, points ) == 8,
	"CDebugPoly in binder/src/collision.rs" );

enum {
	IDT3_CM_ERR_OK = 0,
	IDT3_CM_ERR_VERSION = 1,
	IDT3_CM_ERR_CUTOFF = 2,
	IDT3_CM_ERR_FUNNY_SHADERS = 3,
	IDT3_CM_ERR_FUNNY_SUBMODELS = 4,
	IDT3_CM_ERR_FUNNY_LUMP = 5,
	IDT3_CM_ERR_NO_SHADERS = 6,
	IDT3_CM_ERR_NO_LEAFS = 7,
	IDT3_CM_ERR_NO_PLANES = 8,
	IDT3_CM_ERR_NO_MODELS = 9,
	IDT3_CM_ERR_NO_NODES = 10,
	IDT3_CM_ERR_MAX_SUBMODELS = 11,
	IDT3_CM_ERR_BAD_BRUSHSIDE_SHADER = 12,
	IDT3_CM_ERR_BAD_BRUSH_SHADER = 13,
	IDT3_CM_ERR_BAD_REF = 14,
	IDT3_CM_ERR_MAX_PATCH_VERTS = 15,
	IDT3_CM_ERR_PATCH_BAD_PARAMS = 16,
	IDT3_CM_ERR_PATCH_EVEN = 17,
	IDT3_CM_ERR_PATCH_GRID_SIZE = 18,
	IDT3_CM_ERR_MAX_PATCH_PLANES = 19,
	IDT3_CM_ERR_MAX_FACETS = 20,
	IDT3_CM_ERR_BAD_HANDLE_NEG = 21,
	IDT3_CM_ERR_BAD_HANDLE_RANGE = 22,
	IDT3_CM_ERR_BAD_HANDLE_HIGH = 23,
	IDT3_CM_ERR_BAD_INDEX = 24,
	IDT3_CM_ERR_AREA_RANGE = 25,
	IDT3_CM_ERR_AREA_NEG_REF = 26
};

idt3_cm_world_t	*idt3_rs_cm_new( void );
idt3_cm_world_t	*CM_RustWorld( void ); // idtech3-wasm: for snapshot selection
// idtech3-wasm: for entity clipping (sv_world.c), which asks rust/server
void			CM_RustRules( idt3_cm_rules_t *rules );
void			CM_RustSettle( const idt3_cm_effort_t *effort, const idt3_cm_error_t *error );
int				idt3_rs_cm_load( idt3_cm_world_t *world, const byte *data, size_t length,
					idt3_cm_error_t *error, uint32_t *oddities );
void			idt3_rs_cm_clear( idt3_cm_world_t *world );
// The checksum a map is known by: Com_BlockChecksum of md4.c, in rust/vfs (binder/src/vfs.rs).
uint32_t		idt3_rs_block_checksum( const void *data, int length );
void			idt3_rs_cm_counts( const idt3_cm_world_t *world, int *clusters,
					int *submodels, int *areas );
int				idt3_rs_cm_inline_model( const idt3_cm_world_t *world, int index,
					idt3_cm_error_t *error );
int				idt3_rs_cm_temp_box( idt3_cm_world_t *world, const vec3_t mins,
					const vec3_t maxs, int capsule );
int				idt3_rs_cm_model_bounds( const idt3_cm_world_t *world, int handle,
					vec3_t mins, vec3_t maxs, idt3_cm_error_t *error );
const byte		*idt3_rs_cm_entity_string( const idt3_cm_world_t *world );
const byte		*idt3_rs_cm_cluster_pvs( const idt3_cm_world_t *world, int cluster );
int				idt3_rs_cm_sees( const idt3_cm_world_t *world, const vec3_t eye,
					const vec3_t target );
int				idt3_rs_sv_sees( const idt3_cm_world_t *world, const vec3_t eye,
					const vec3_t target, int doors, int noAreas, int *lookups );
int				idt3_rs_cm_leaf_info( const idt3_cm_world_t *world, int leaf, int want_area,
					idt3_cm_error_t *error );
int				idt3_rs_cm_point_leaf( const idt3_cm_world_t *world, const vec3_t point,
					idt3_cm_effort_t *effort );
int				idt3_rs_cm_box_leafnums( const idt3_cm_world_t *world, const vec3_t mins,
					const vec3_t maxs, int *list, int list_size, int *last_leaf );
int				idt3_rs_cm_point_contents( const idt3_cm_world_t *world, const vec3_t point,
					int handle, const vec3_t origin, const float *axes,
					idt3_cm_effort_t *effort, idt3_cm_error_t *error );
int				idt3_rs_cm_trace( idt3_cm_world_t *world, const vec3_t start, const vec3_t end,
					const vec3_t mins, const vec3_t maxs, int handle, int mask, int capsule,
					const vec3_t origin, const float *axes, int transformed,
					const idt3_cm_rules_t *rules, trace_t *out_trace,
					idt3_cm_effort_t *effort, idt3_cm_error_t *error );
int				idt3_rs_cm_adjust_area_portal( idt3_cm_world_t *world, int area1, int area2,
					int open, idt3_cm_error_t *error );
int				idt3_rs_cm_areas_connected( const idt3_cm_world_t *world, int area1, int area2,
					int no_areas, idt3_cm_error_t *error );
int				idt3_rs_cm_write_area_bits( const idt3_cm_world_t *world, byte *buffer,
					int area, int no_areas );
int				idt3_rs_cm_debug_surface_build( idt3_cm_world_t *world, float debug_size,
					int *chopped_warnings );
int				idt3_rs_cm_debug_surface_poly( const idt3_cm_world_t *world, int index,
					idt3_cm_debug_poly_t *poly );

#endif
