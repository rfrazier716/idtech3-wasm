/*
 * idtech3-wasm: impact marks in rust/render, through binder/src/decal.rs.
 * Every function is listed in binder/seams.toml.
 */
#ifndef TR_MARKS_RUST_H
#define TR_MARKS_RUST_H

#include <stddef.h>
#include <stdint.h>

// The surfaces of one map that take marks.
typedef struct idt3_marks_s idt3_marks_t;

typedef enum {
	IDT3_MARKS_FLAT = 0,
	IDT3_MARKS_CURVED = 1,		// two triangles per cell of the grid
	IDT3_MARKS_MESH = 2
} idt3_mark_shape_t;

typedef struct {
	int32_t			shape;			// idt3_mark_shape_t
	float			normal[3];		// if flat
	float			dist;
	const void		*vertices;		// each starts with its position
	uint32_t		vertexSize;
	uint32_t		numVertices;
	const uint16_t	*indexes;
	uint32_t		numIndexes;
} idt3_mark_surface_t;

typedef struct {
	const float		(*polygon)[3];
	uint32_t		numCorners;
	float			path[3];
	int32_t			meshes;			// mark these, too
	uint32_t		maxPoints;
	uint32_t		maxFragments;
} idt3_mark_query_t;

#ifdef __wasm__
_Static_assert( sizeof( idt3_mark_surface_t ) == 40, "mirrored in decal.rs" );
_Static_assert( offsetof( idt3_mark_surface_t, numIndexes ) == 36, "mirrored in decal.rs" );
_Static_assert( sizeof( idt3_mark_query_t ) == 32, "mirrored in decal.rs" );
_Static_assert( offsetof( idt3_mark_query_t, maxFragments ) == 28, "mirrored in decal.rs" );
_Static_assert( sizeof( markFragment_t ) == 8, "mirrored in decal.rs" );
#endif

// NULL if the map cannot be used. Copies what it needs, as does _add.
idt3_marks_t *idt3_rs_marks_new( const void *map, size_t length );
void	idt3_rs_marks_free( idt3_marks_t *marks );
void	idt3_rs_marks_add( idt3_marks_t *marks, uint32_t number, const idt3_mark_surface_t *surface );
uint32_t idt3_rs_marks_project( idt3_marks_t *marks, const idt3_mark_query_t *query,
			float (*points)[3], markFragment_t *fragments );

#endif
