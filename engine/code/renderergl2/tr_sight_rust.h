/*
 * idtech3-wasm: inPVS in rust/render, through binder/src/sight.rs.
 * Every function is listed in binder/seams.toml.
 */
#ifndef TR_SIGHT_RUST_H
#define TR_SIGHT_RUST_H

#include <stddef.h>
#include <stdint.h>

// Which cluster each point of one map lies in.
typedef struct idt3_sight_s idt3_sight_t;

// NULL if the map cannot be used. Copies what it needs.
idt3_sight_t *idt3_rs_sight_new( const void *map, size_t length );
void	idt3_rs_sight_free( idt3_sight_t *sight );
int32_t	idt3_rs_sight_cluster( const idt3_sight_t *sight, const float *point );
// seen: a row of collision's visibility (CM_ClusterPVS), or NULL.
int32_t	idt3_rs_sight_sees( const idt3_sight_t *sight, const uint8_t *seen, const float *to );

#endif
