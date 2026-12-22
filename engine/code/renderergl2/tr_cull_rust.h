/*
 * idtech3-wasm: is a box or a ball inside the view, in rust/render, through
 * binder/src/cull.rs. Every function is listed in binder/seams.toml.
 */
#ifndef TR_CULL_RUST_H
#define TR_CULL_RUST_H

#include <stdint.h>

// Where a model sits: local points go to world as origin + sum( axis[i] * p[i] ).
typedef struct {
	float	origin[3];
	float	axis[3][3];
} idt3_pose_t;

#ifdef __wasm__
_Static_assert( sizeof( cplane_t ) == 20, "mirrored in cull.rs" );
_Static_assert( sizeof( mdvFrame_t ) == 40, "mirrored in cull.rs" );
_Static_assert( sizeof( idt3_pose_t ) == 48, "mirrored in cull.rs" );
// A model between frames newFrame and oldFrame (same: they are one frame; scaled: skip balls).
// Answer: CULL_* in bits 0-1; bits 2-3: 0 balls decided, 1 balls agreed on clip, 2 box decided.
int	idt3_rs_cull_model( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled );

#endif

// All answer CULL_IN, CULL_CLIP or CULL_OUT. noCull turns culling off, except for a world box.
int	idt3_rs_cull_box( const cplane_t *planes, int numPlanes, const vec3_t bounds[2] );
int	idt3_rs_cull_local_box( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t bounds[2] );
int	idt3_rs_cull_ball( const cplane_t *planes, int numPlanes, int noCull, const vec3_t point, float radius );
int	idt3_rs_cull_local_ball( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const vec3_t point, float radius );

// A model between frames newFrame and oldFrame (same: they are one frame; scaled: skip balls).
// Answer: CULL_* in bits 0-1; bits 2-3: 0 balls decided, 1 balls agreed on clip, 2 box decided.
int	idt3_rs_cull_model( const cplane_t *planes, int numPlanes, int noCull, const idt3_pose_t *pose,
		const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled );

// tr_mesh.c: the cull of a model between two frames, for MD3, MDR and IQM alike, with the r_speeds
// counters of the C ball and box tests. Scaled models and IQM (scaled 1) are judged by the box alone.
int	R_CullFrames( const mdvFrame_t *newFrame, const mdvFrame_t *oldFrame, int same, int scaled );

#endif
