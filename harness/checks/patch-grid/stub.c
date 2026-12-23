/* A library that leaves the control points as they are and writes no normals, for the negative test. */
#include "tr_local.h"
void idt3_rs_patch_grid( int width, int height, const srfVert_t *points, float tolerance,
		srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE], float errorTable[2][MAX_GRID_SIZE], int *outWidth, int *outHeight ) {
	int i, j;
	for ( j = 0; j < height; j++ ) for ( i = 0; i < width; i++ ) ctrl[j][i] = points[j * width + i];
	memset( errorTable, 0, 2 * MAX_GRID_SIZE * sizeof( float ) );
	*outWidth = width; *outHeight = height;
}
void idt3_rs_patch_normals( int width, int height, srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE] ) {}
