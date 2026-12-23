/*
 * idtech3-wasm: the light at a point in rust/render, through
 * binder/src/light.rs. Every function is listed in binder/seams.toml.
 */
#ifndef TR_LIGHT_RUST_H
#define TR_LIGHT_RUST_H

#include <stddef.h>
#include <stdint.h>

// The light grid of one map.
typedef struct idt3_light_grid_s idt3_light_grid_t;

typedef struct {
	float			origin[3];
	float			cellsPerUnit[3];
	int32_t			count[3];
	const uint8_t	*samples;		// 8 bytes each, as in the map
	const uint16_t	*fineColors;	// 6 each, instead of those in samples, or NULL
	const float		*sines;			// FUNCTABLE_SIZE
} idt3_light_layout_t;

typedef struct {
	float	ambient[3];
	float	directed[3];
	float	toward[3];
} idt3_light_t;

#ifdef __wasm__
_Static_assert( sizeof( idt3_light_layout_t ) == 48, "mirrored in light.rs" );
_Static_assert( offsetof( idt3_light_layout_t, sines ) == 44, "mirrored in light.rs" );
_Static_assert( sizeof( idt3_light_t ) == 36, "mirrored in light.rs" );
_Static_assert( offsetof( idt3_light_t, toward ) == 24, "mirrored in light.rs" );
_Static_assert( sizeof( dlight_t ) == 44, "mirrored in light.rs" );
_Static_assert( offsetof( dlight_t, radius ) == 24, "mirrored in light.rs" );
_Static_assert( offsetof( dlight_t, transformed ) == 28, "mirrored in light.rs" );
_Static_assert( FUNCTABLE_SIZE == 1024, "mirrored in light.rs" );
#endif

// NULL if there are no samples. Copies what it needs.
idt3_light_grid_t *idt3_rs_light_new( const idt3_light_layout_t *layout );
void	idt3_rs_light_free( idt3_light_grid_t *grid );
void	idt3_rs_light_at( const idt3_light_grid_t *grid, const float point[3], idt3_light_t *light );
// Where light comes from for a surface that faces normal.
void	idt3_rs_light_toward( const idt3_light_grid_t *grid, const float point[3], const float normal[3],
			float toward[3] );
// What the light becomes on an object, with a minimum and dynamic lights.
void	idt3_rs_light_add_lamps( idt3_light_t *light, float least, const float point[3],
			const dlight_t *lamps, uint32_t numLamps );
// Puts the place of each lamp, in the space of the body at origin turned by
// axis (3 x 3), into its transformed.
void	idt3_rs_lights_place( dlight_t *lamps, int numLamps, const float origin[3], const float *axis );
// The same, then one bit for each lamp that may reach bounds (least, then most
// corner, in that space).
uint32_t	idt3_rs_lights_near_box( dlight_t *lamps, int numLamps, const float origin[3],
			const float *axis, const float *bounds );

// The probe nearest to point among count, the first one's place at first and
// the next ones stride bytes on, counted from 1; 0 if none is nearer than the
// squared distance within.
int		idt3_rs_probe_nearest( const float *first, size_t stride, int count, const float point[3], float within );

#endif
