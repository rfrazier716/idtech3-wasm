/*
 * idtech3-wasm: size and tags of models on top of rust/render.
 *
 * Included by tr_model.c in place of its own code for this, which it still
 * contains as the reference (IDT3_C_TAGS). C loads the files and knows which
 * model a handle means. It also answers for maps and IQM, whose joints it
 * computes for drawing as well.
 */
#include "tr_model_rust.h"

// Not on the hunk, so clearing that does no harm.
static idt3_rigs_t	*s_rigs;

static void ClearRigs( void ) {
	if ( s_rigs ) {
		idt3_rs_rigs_free( s_rigs );
	}
	s_rigs = idt3_rs_rigs_new();
}

static int AddRig( const void *file, int length, const char *name ) {
	const int	rig = idt3_rs_rigs_add( s_rigs, file, length );

	if ( !rig ) {
		ri.Printf( PRINT_WARNING, "WARNING: the frames or tags of %s are damaged, nothing can be attached to it\n", name );
	}
	return rig;
}

// 0 if there is none. The best level of detail counts.
static int RigOf( const model_t *model ) {
	if ( model->mdv[0] ) {
		return model->mdv[0]->rig;
	}
	return model->type == MOD_MDR ? model->rig : 0;
}

int R_PlaceOfTag( orientation_t *tag, qhandle_t handle, int startFrame, int endFrame,
					 float frac, const char *tagName ) {
	const model_t	*model = R_GetModelByHandle( handle );

	if ( !model->mdv[0] && model->type == MOD_IQM ) {
		return R_IQMLerpTag( tag, model->modelData, startFrame, endFrame, frac, tagName );
	}
	if ( !idt3_rs_rig_place( s_rigs, RigOf( model ), tagName, startFrame, endFrame, frac, tag ) ) {
		AxisClear( tag->axis );
		VectorClear( tag->origin );
		return qfalse;
	}
	return qtrue;
}

void R_SizeOfModel( qhandle_t handle, vec3_t mins, vec3_t maxs ) {
	const model_t	*model = R_GetModelByHandle( handle );
	const float		*bounds = NULL;

	if ( model->type == MOD_BRUSH ) {
		bounds = model->bmodel->bounds[0];
	} else if ( model->type == MOD_IQM ) {
		bounds = ( (const iqmData_t *)model->modelData )->bounds;
	} else if ( model->type != MOD_BAD
		&& idt3_rs_rig_bounds( s_rigs, model->type == MOD_MDR ? model->rig : RigOf( model ), mins, maxs ) ) {
		return;
	}
	if ( bounds ) {
		VectorCopy( bounds, mins );
		VectorCopy( bounds + 3, maxs );
	} else {
		VectorClear( mins );
		VectorClear( maxs );
	}
}
