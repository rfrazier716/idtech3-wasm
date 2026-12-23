/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include "tr_local.h"

extern int	hostFault;

void __real_idt3_rs_patch_grid( int width, int height, const srfVert_t *points, float tolerance,
	srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE], float errorTable[2][MAX_GRID_SIZE], int *outWidth, int *outHeight );
void __real_idt3_rs_patch_normals( int width, int height, srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE] );

void __wrap_idt3_rs_patch_grid( int width, int height, const srfVert_t *points, float tolerance,
		srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE], float errorTable[2][MAX_GRID_SIZE], int *outWidth, int *outHeight ) {
	if ( hostFault == 1 ) tolerance *= 2;											// tolerance ignored half way
	if ( hostFault == 2 ) tolerance = tolerance * 1.01f;							// tolerance a little off
	__real_idt3_rs_patch_grid( width, height, points, tolerance, ctrl, errorTable, outWidth, outHeight );
	if ( hostFault == 3 ) ctrl[1][1].xyz[2] += 0.001f;								// a point off its curve
	if ( hostFault == 4 ) ctrl[0][0].color[1] ^= 1;									// a colour rounded otherwise
	if ( hostFault == 5 ) errorTable[0][1] *= 1.0001f;								// an error a little off
	if ( hostFault == 6 ) errorTable[1][*outHeight - 2] *= 1.0001f;					// an error down the height off
	if ( hostFault == 7 ) ctrl[0][0].normal[0] += 1;								// a normal rounded otherwise
	if ( hostFault == 8 ) ctrl[*outHeight - 1][*outWidth - 1].st[0] = -ctrl[*outHeight - 1][*outWidth - 1].st[0];
	if ( hostFault == 9 ) ctrl[0][1].lightdir[0] = 7;								// light direction kept
}

void __wrap_idt3_rs_patch_normals( int width, int height, srfVert_t ctrl[MAX_GRID_SIZE][MAX_GRID_SIZE] ) {
	__real_idt3_rs_patch_normals( width, height, ctrl );
	if ( hostFault == 10 ) ctrl[height / 2][width / 2].normal[2] = -ctrl[height / 2][width / 2].normal[2];
}
