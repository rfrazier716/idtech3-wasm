/*
 * idtech3-wasm: size and tags of models in rust/render, through
 * binder/src/rig.rs. Every function is listed in binder/seams.toml.
 */
#ifndef TR_MODEL_RUST_H
#define TR_MODEL_RUST_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// All models loaded since the renderer started. They are numbered from 1.
typedef struct idt3_rigs_s idt3_rigs_t;

#ifdef __wasm__
_Static_assert( sizeof( orientation_t ) == 48, "mirrored in rig.rs" );
_Static_assert( offsetof( orientation_t, axis ) == 12, "mirrored in rig.rs" );
#endif

idt3_rigs_t *idt3_rs_rigs_new( void );
void	idt3_rs_rigs_free( idt3_rigs_t *rigs );
// Takes an MD3 or MDR file and copies what it needs. 0 if it is damaged.
uint32_t idt3_rs_rigs_add( idt3_rigs_t *rigs, const void *file, size_t length );
// These return false and write nothing if there is no such rig or tag.
bool	idt3_rs_rig_bounds( const idt3_rigs_t *rigs, uint32_t number, float mins[3], float maxs[3] );
bool	idt3_rs_rig_place( const idt3_rigs_t *rigs, uint32_t number, const char *tag, int32_t from, int32_t to,
			float part, orientation_t *place );

#endif
