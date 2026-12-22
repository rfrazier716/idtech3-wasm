/* A library that does nothing, for the negative test. */
#include <stdint.h>
typedef struct dlight_s dlight_t;
void idt3_rs_lights_place( dlight_t *lamps, int numLamps, const float *origin, const float *axis ) {}
uint32_t idt3_rs_lights_near_box( dlight_t *lamps, int numLamps, const float *origin, const float *axis,
	const float *bounds ) { return 0; }
