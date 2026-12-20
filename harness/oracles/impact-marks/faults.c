/* Sits between the shim and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "renderergl2/tr_local.h"
#include "renderergl2/tr_marks_rust.h"

#define WRAP( type, name, parameters ) \
	type __real_##name parameters; type __wrap_##name parameters

extern int	hostFault;

WRAP( void, idt3_rs_marks_add, ( idt3_marks_t *marks, uint32_t number, const idt3_mark_surface_t *surface ) ) {
	idt3_mark_surface_t s = *surface;

	if ( hostFault == 1 && number % 16 == 3 ) return;
	if ( hostFault == 2 && s.shape == IDT3_MARKS_FLAT ) s.shape = IDT3_MARKS_MESH;
	if ( hostFault == 3 && s.shape == IDT3_MARKS_CURVED ) s.shape = IDT3_MARKS_MESH;
	if ( hostFault == 4 && s.shape == IDT3_MARKS_MESH ) s.shape = IDT3_MARKS_CURVED;
	if ( hostFault == 5 ) s.dist += 64;
	if ( hostFault == 6 ) VectorInverse( s.normal );
	if ( hostFault == 7 ) number++;
	if ( hostFault == 8 ) s.numIndexes -= 3;
	if ( hostFault == 9 ) {			// the second triangle of a cell for the first
		s.indexes += 3;
		s.numIndexes -= 3;
	}
	__real_idt3_rs_marks_add( marks, number, &s );
}

WRAP( uint32_t, idt3_rs_marks_project, ( idt3_marks_t *marks, const idt3_mark_query_t *query,
		float (*points)[3], markFragment_t *fragments ) ) {
	idt3_mark_query_t	q = *query;
	uint32_t			count;

	if ( hostFault == 10 ) q.meshes = !q.meshes;
	if ( hostFault == 11 ) q.maxPoints++;
	if ( hostFault == 12 && q.maxFragments > 1 ) q.maxFragments--;
	if ( hostFault == 13 && q.numCorners > 1 ) q.numCorners--;
	if ( hostFault == 14 ) VectorScale( q.path, 1.5f, q.path );
	if ( hostFault == 15 ) q.path[0] += 0.001f;
	count = __real_idt3_rs_marks_project( marks, &q, points, fragments );
	if ( hostFault == 16 && count ) points[0][2] += 0.01f;
	if ( hostFault == 17 && count ) fragments[count - 1].numPoints--;
	if ( hostFault == 18 && count > 1 ) {	// same pieces, other order
		const markFragment_t first = fragments[0];

		fragments[0] = fragments[1];
		fragments[1] = first;
	}
	return hostFault == 19 && count ? count - 1 : count;
}
