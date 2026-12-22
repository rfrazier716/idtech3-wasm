/* Fault injection between cm_rust.c and libidt3_binder.a (--wrap=idt3_rs_cm_*).
 * Each hostFault number spoils one specific collision behavior; check.py --negative-test
 * proves every single fault is caught. */
#include "host.h"
#include "qcommon/cm_rust.h"

#define WRAP( ret, name, params ) \
	ret __real_##name params; \
	ret __wrap_##name params

WRAP( int, idt3_rs_cm_load, ( idt3_cm_world_t *world, const byte *data, size_t length,
							  idt3_cm_error_t *error, uint32_t *oddities ) ) {
	int r = __real_idt3_rs_cm_load( world, data, length, error, oddities );
	if ( hostFault == 1 && !r ) {
		error->code = IDT3_CM_ERR_OK;
		return 1;
	}
	return r;
}

WRAP( int, idt3_rs_cm_model_bounds, ( const idt3_cm_world_t *world, int handle,
									  vec3_t mins, vec3_t maxs, idt3_cm_error_t *error ) ) {
	int r = __real_idt3_rs_cm_model_bounds( world, handle, mins, maxs, error );
	if ( hostFault == 2 && r ) {
		maxs[0] += 1.0f;
	}
	if ( hostFault == 3 && !r ) {
		VectorClear( mins );
		VectorClear( maxs );
		error->code = IDT3_CM_ERR_OK;
		return 1;
	}
	return r;
}

WRAP( int, idt3_rs_cm_temp_box, ( idt3_cm_world_t *world, const vec3_t mins,
								  const vec3_t maxs, int capsule ) ) {
	if ( hostFault == 4 ) {
		vec3_t shifted = { maxs[0] + 2.0f, maxs[1], maxs[2] };
		return __real_idt3_rs_cm_temp_box( world, mins, shifted, capsule );
	}
	return __real_idt3_rs_cm_temp_box( world, mins, maxs, capsule );
}

WRAP( const byte *, idt3_rs_cm_cluster_pvs, ( const idt3_cm_world_t *world, int cluster ) ) {
	static byte spoiled[4096];
	const byte *row = __real_idt3_rs_cm_cluster_pvs( world, cluster );
	if ( hostFault == 5 && row ) {
		memcpy( spoiled, row, 32 );
		spoiled[0] ^= 0x01;
		return spoiled;
	}
	return row;
}

WRAP( int, idt3_rs_cm_leaf_info, ( const idt3_cm_world_t *world, int leaf, int want_area,
								   idt3_cm_error_t *error ) ) {
	int r = __real_idt3_rs_cm_leaf_info( world, leaf, want_area, error );
	if ( hostFault == 6 && !want_area ) return r + 1;
	if ( hostFault == 7 && want_area ) return r + 1;
	return r;
}

WRAP( int, idt3_rs_cm_point_leaf, ( const idt3_cm_world_t *world, const vec3_t point,
									idt3_cm_effort_t *effort ) ) {
	int r = __real_idt3_rs_cm_point_leaf( world, point, effort );
	if ( hostFault == 8 ) return 0;
	return r;
}

WRAP( int, idt3_rs_cm_box_leafnums, ( const idt3_cm_world_t *world, const vec3_t mins,
									  const vec3_t maxs, int *list, int list_size, int *last_leaf ) ) {
	int r = __real_idt3_rs_cm_box_leafnums( world, mins, maxs, list, list_size, last_leaf );
	if ( hostFault == 9 && r > 0 ) return r - 1;
	if ( hostFault == 10 && last_leaf ) *last_leaf ^= 1;
	return r;
}

WRAP( int, idt3_rs_cm_point_contents, ( const idt3_cm_world_t *world, const vec3_t point,
										int handle, const vec3_t origin, const float *axes,
										idt3_cm_effort_t *effort, idt3_cm_error_t *error ) ) {
	if ( hostFault == 11 && axes ) axes = NULL;
	{
		int r = __real_idt3_rs_cm_point_contents( world, point, handle, origin, axes, effort, error );
		if ( hostFault == 12 ) return 0;
		return r;
	}
}

WRAP( int, idt3_rs_cm_trace, ( idt3_cm_world_t *world, const vec3_t start, const vec3_t end,
							   const vec3_t mins, const vec3_t maxs, int handle, int mask,
							   int capsule, const vec3_t origin, const float *axes, int transformed,
							   const idt3_cm_rules_t *rules, trace_t *out_trace,
							   idt3_cm_effort_t *effort, idt3_cm_error_t *error ) ) {
	idt3_cm_rules_t mod_rules = *rules;
	if ( hostFault == 13 ) capsule = 0;
	if ( hostFault == 14 && axes ) axes = NULL;
	if ( hostFault == 15 ) mod_rules.no_curves = 1;
	if ( hostFault == 16 ) mod_rules.point_curve_clip = 0;
	{
		int r = __real_idt3_rs_cm_trace( world, start, end, mins, maxs, handle, mask, capsule,
			origin, axes, transformed, &mod_rules, out_trace, effort, error );
		if ( r ) {
			if ( hostFault == 17 && out_trace->fraction < 1.0f ) out_trace->fraction += 0.01f;
			if ( hostFault == 18 && out_trace->fraction < 1.0f ) out_trace->plane.normal[0] = -out_trace->plane.normal[0];
			if ( hostFault == 19 ) out_trace->surfaceFlags ^= 1;
			if ( hostFault == 20 ) out_trace->startsolid = qfalse;
		}
		return r;
	}
}

WRAP( int, idt3_rs_cm_adjust_area_portal, ( idt3_cm_world_t *world, int area1, int area2,
											int open, idt3_cm_error_t *error ) ) {
	if ( hostFault == 21 ) return 1;
	return __real_idt3_rs_cm_adjust_area_portal( world, area1, area2, open, error );
}

WRAP( int, idt3_rs_cm_write_area_bits, ( const idt3_cm_world_t *world, byte *buffer,
										 int area, int no_areas ) ) {
	int r = __real_idt3_rs_cm_write_area_bits( world, buffer, area, no_areas );
	if ( hostFault == 22 && r > 0 ) buffer[0] ^= 0x02;
	return r;
}

WRAP( int, idt3_rs_cm_debug_surface_build, ( idt3_cm_world_t *world, float debug_size,
											 int *chopped_warnings ) ) {
	if ( hostFault == 23 ) return -1;
	return __real_idt3_rs_cm_debug_surface_build( world, debug_size, chopped_warnings );
}
