/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>

extern int	hostFault;

int __real_idt3_rs_cube_face( int side, float *axes );

int __wrap_idt3_rs_cube_face( int side, float *axes ) {
	int known;

	if ( hostFault == 1 && side == 5 ) side = 4;			/* two sides look the same way */
	if ( hostFault == 2 && side == 2 ) side = 3;			/* -Y looks along +Y */
	known = __real_idt3_rs_cube_face( side, axes );
	if ( hostFault == 3 && known ) { float t = axes[3]; axes[3] = axes[6]; axes[6] = t; }	/* right and up swapped */
	if ( hostFault == 4 && known && side == 0 ) axes[8] = -axes[8];							/* up flipped on one side */
	if ( hostFault == 5 && !known ) memset( axes, 0, 9 * sizeof( float ) );					/* a missing side is cleared */
	if ( hostFault == 6 && known && side == 1 ) axes[0] = 0.999999f;						/* one step off */
	return known;
}
