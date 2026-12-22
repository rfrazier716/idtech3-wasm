/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;
struct cplane_s;

int __real_idt3_rs_box_on_plane_side( const float *mins, const float *maxs, const struct cplane_s *p );

int __wrap_idt3_rs_box_on_plane_side( const float *mins, const float *maxs, const struct cplane_s *p ) {
	int n = __real_idt3_rs_box_on_plane_side( mins, maxs, p );
	const unsigned char *kind = (const unsigned char *)p + 16;	// cplane_t: normal, dist, type, signbits
	if ( hostFault == 1 && n == 3 ) n = 1;							// both reported as front only
	if ( hostFault == 2 ) n = ( n == 1 ) ? 2 : ( n == 2 ) ? 1 : n;	// front and behind exchanged
	if ( hostFault == 3 && kind[0] < 3 && n != 3 ) n = 3;			// a box touching an axial plane counts as both
	if ( hostFault == 4 && kind[1] >= 8 ) n = 3;					// large sign bits not zeroed
	if ( hostFault == 5 && kind[0] >= 3 && n == 2 ) n = 3;			// the far corner counts as in front too
	if ( hostFault == 6 && kind[0] >= 3 ) {							// sign bits ignored: the planes' normals read as positive
		n = __real_idt3_rs_box_on_plane_side( mins, maxs, p ) ^ ( ( kind[1] & 1 ) ? 1 : 0 );
	}
	return n;
}
