/*
 * idtech3-wasm: which surfaces of the map a view draws, in rust/render
 * (world.rs), through binder/src/sight.rs. Every function is listed in
 * binder/seams.toml.
 */
#ifndef TR_WORLD_RUST_H
#define TR_WORLD_RUST_H

#include <stddef.h>
#include <stdint.h>

// The visibility of one map, and what it remembers between views.
typedef struct idt3_sight_s idt3_sight_t;

typedef struct {
	float	normal[3];
	float	dist;
} idt3_sight_plane_t;

typedef struct {
	idt3_sight_plane_t	plane;
	float				mins[3];
	float				maxs[3];
	int32_t				children[2];	// below zero: leaf -1 - child, as in the map file
} idt3_sight_split_t;

typedef struct {
	float	mins[3];
	float	maxs[3];
	int32_t	cluster;
	int32_t	area;
	int32_t	firstSurface;	// into leafSurfaces
	int32_t	numSurfaces;
} idt3_sight_leaf_t;

enum {
	IDT3_SIGHT_FACE,
	IDT3_SIGHT_CURVE,
	IDT3_SIGHT_SOUP,
	IDT3_SIGHT_FLARE,
	IDT3_SIGHT_OTHER
};

enum {
	IDT3_SIGHT_BOX = 1,		// CULLINFO_BOX
	IDT3_SIGHT_BALL = 2,	// CULLINFO_SPHERE
	IDT3_SIGHT_PLANE = 4	// CULLINFO_PLANE
};

typedef struct {
	uint8_t				fabric;		// IDT3_SIGHT_FACE...
	uint8_t				reach;		// IDT3_SIGHT_BOX | ...
	uint8_t				facing;		// cullType_t of its material
	uint8_t				unused;
	idt3_sight_plane_t	plane;
	float				bounds[2][3];
	float				center[3];
	float				radius;
} idt3_sight_surface_t;

typedef struct {
	const idt3_sight_split_t	*splits;
	uint32_t					numSplits;
	const idt3_sight_leaf_t		*leaves;
	uint32_t					numLeaves;
	const int32_t				*leafSurfaces;
	uint32_t					numLeafSurfaces;
	const idt3_sight_surface_t	*surfaces;
	uint32_t					numSurfaces;
	uint32_t					worldSurfaces;	// the first ones; the others are doors and platforms
	int32_t						clusters;
	const uint8_t				*vis;			// NULL if the map has none: everything is seen
	uint32_t					visBytes;
	int32_t						clusterBytes;
} idt3_sight_layout_t;

typedef struct {
	float	origin[3];
	float	radius;
} idt3_sight_glow_t;

typedef struct {
	float				light[3];
	float				lightRadius;
	float				around[3];
	float				aroundRadius;
	idt3_sight_plane_t	behind;
} idt3_sight_shade_t;

enum {
	IDT3_SIGHT_PICTURE,
	IDT3_SIGHT_LAMP_SHADOW,		// VPF_SHADOWMAP
	IDT3_SIGHT_DEPTH			// VPF_DEPTHSHADOW
};

enum {
	IDT3_SIGHT_FAR_PLANE = 1 << 0,
	IDT3_SIGHT_ORTHOGRAPHIC = 1 << 1,
	IDT3_SIGHT_AREAS_CHANGED = 1 << 2,
	IDT3_SIGHT_NO_CULL = 1 << 3,
	IDT3_SIGHT_NO_CURVES = 1 << 4,
	IDT3_SIGHT_FACE_CULL = 1 << 5,
	IDT3_SIGHT_LOCK_PVS = 1 << 6,
	IDT3_SIGHT_SHOW_CLUSTER = 1 << 7,
	IDT3_SIGHT_SHOW_CLUSTER_CHANGED = 1 << 8
};

typedef struct {
	float						pvsOrigin[3];
	float						eye[3];
	float						forward[3];
	idt3_sight_plane_t			frustum[5];		// left, right, bottom, top, far
	uint8_t						closedAreas[32];
	uint32_t					purpose;		// IDT3_SIGHT_PICTURE...
	uint32_t					flags;			// IDT3_SIGHT_FAR_PLANE | ...
	const idt3_sight_glow_t		*glows;
	uint32_t					numGlows;
	const idt3_sight_shade_t	*shades;
	uint32_t					numShades;
} idt3_sight_view_t;

typedef struct {
	uint32_t	surface;
	uint32_t	glows;	// bits of the lights that may reach it
	uint32_t	shades;
} idt3_sight_drawn_t;

// Where a door or platform stands; its surfaces are in its own space.
typedef struct {
	float	origin[3];
	float	axis[3][3];
	float	eye[3];		// the eye in its space
} idt3_sight_door_t;

enum {
	IDT3_SIGHT_NOTE_NONE,
	IDT3_SIGHT_NOTE_BACK,		// "found cluster"
	IDT3_SIGHT_NOTE_ENTERED		// "cluster"
};

typedef struct {
	// Valid until the next call
	const idt3_sight_drawn_t	*drawn;
	uint32_t					numDrawn;
	const uint32_t				*beyond;	// seen surfaces past worldSurfaces
	uint32_t					numBeyond;
	float						bounds[2][3];
	uint32_t					darkGlows;	// lights that reach no seen leaf
	uint32_t					leaves;
	uint32_t					note;		// IDT3_SIGHT_NOTE_...
	int32_t						noteCluster;
	int32_t						noteArea;
	int32_t						noteSet;
	uint32_t					showClusterTaken;
} idt3_sight_selection_t;

#ifdef __wasm__
_Static_assert( sizeof( idt3_sight_split_t ) == 48, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_leaf_t ) == 40, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_surface_t ) == 60, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_layout_t ) == 52, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_shade_t ) == 48, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_view_t ) == 172, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_selection_t ) == 68, "mirrored in sight.rs" );
_Static_assert( sizeof( idt3_sight_door_t ) == 60, "mirrored in sight.rs" );
#endif

// NULL if the tree is broken. Copies what it needs.
idt3_sight_t	*idt3_rs_sight_new( const idt3_sight_layout_t *layout );
void			idt3_rs_sight_free( idt3_sight_t *sight );
void			idt3_rs_sight_select( idt3_sight_t *sight, const idt3_sight_view_t *view,
					idt3_sight_selection_t *selection );

uint32_t		idt3_rs_sight_doors( idt3_sight_t *sight, const idt3_sight_view_t *view,
					const idt3_sight_door_t *door, const uint32_t *surfaces, uint32_t count,
					uint32_t lit, const idt3_sight_drawn_t **drawn );

#endif
