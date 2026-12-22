/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_view_planes( float *normals, float *dists, int *signbits, const float *origin, const float *axis,
	float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep );

int __wrap_idt3_rs_view_planes( float *normals, float *dists, int *signbits, const float *origin, const float *axis,
		float xmin, float xmax, float ymax, float zProj, float zFar, float stereoSep ) {
	int n;
	if ( hostFault == 1 ) stereoSep = 0;											// stereo ignored
	if ( hostFault == 2 ) { float t = xmin; xmin = xmax; xmax = t; }				// lens sides exchanged
	n = __real_idt3_rs_view_planes( normals, dists, signbits, origin, axis, xmin, xmax, ymax, zProj, zFar, stereoSep );
	if ( hostFault == 3 && n == 5 ) n = 4;											// far plane dropped
	if ( hostFault == 4 ) dists[2] += 0.001f;										// one distance a hair off
	if ( hostFault == 5 ) signbits[1] ^= 1;											// a sign bit wrong
	if ( hostFault == 6 ) { float t = normals[6]; normals[6] = normals[7]; normals[7] = t; }	// parts swapped
	if ( hostFault == 7 && n == 5 ) dists[4] = -dists[4];							// far side flipped
	if ( hostFault == 8 ) normals[9] *= 1.0001f;									// 0.01% off
	return n;
}
