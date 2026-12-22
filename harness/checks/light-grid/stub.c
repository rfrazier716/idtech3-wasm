/* A library that does nothing, for the negative test. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_light_rust.h"

static int something;

idt3_light_grid_t *idt3_rs_light_new( const idt3_light_layout_t *layout ) { return (idt3_light_grid_t *)&something; }
void idt3_rs_light_free( idt3_light_grid_t *grid ) {}
void idt3_rs_light_at( const idt3_light_grid_t *grid, const float point[3], idt3_light_t *light ) {
	memset( light, 0, sizeof( *light ) );
}
void idt3_rs_light_toward( const idt3_light_grid_t *grid, const float point[3], const float normal[3],
		float toward[3] ) {}
void idt3_rs_light_add_lamps( idt3_light_t *light, float least, const float point[3],
		const dlight_t *lamps, uint32_t numLamps ) {}
