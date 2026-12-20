/* A library that does nothing, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_model_rust.h"

static int something;

idt3_rigs_t *idt3_rs_rigs_new( void ) { return (idt3_rigs_t *)&something; }
void idt3_rs_rigs_free( idt3_rigs_t *rigs ) {}
uint32_t idt3_rs_rigs_add( idt3_rigs_t *rigs, const void *file, size_t length ) { return 1; }
bool idt3_rs_rig_bounds( const idt3_rigs_t *rigs, uint32_t number, float mins[3], float maxs[3] ) { return true; }
bool idt3_rs_rig_place( const idt3_rigs_t *rigs, uint32_t number, const char *tag, int32_t from, int32_t to,
		float part, orientation_t *place ) { return true; }
