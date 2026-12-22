/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void __real_idt3_rs_projection_sides( float *matrix, float xmax, float ymax, float zProj, float stereo );
void __real_idt3_rs_projection_depth( float *matrix, float zNear, float zFar, const float *portal,
	const float *axis, const float *origin );

void __wrap_idt3_rs_projection_sides( float *matrix, float xmax, float ymax, float zProj, float stereo ) {
	if ( hostFault == 1 ) stereo = 0;												// stereo ignored
	if ( hostFault == 2 ) { float t = xmax; xmax = ymax; ymax = t; }				// lens axes exchanged
	__real_idt3_rs_projection_sides( matrix, xmax, ymax, zProj, stereo );
	if ( hostFault == 3 ) matrix[8] = -matrix[8];									// shift side flipped
	if ( hostFault == 4 ) matrix[11] = 1;											// w sign
	if ( hostFault == 5 ) matrix[5] *= 1.0001f;										// 0.01% off
}

void __wrap_idt3_rs_projection_depth( float *matrix, float zNear, float zFar, const float *portal,
		const float *axis, const float *origin ) {
	float p[4];
	if ( hostFault == 6 ) portal = 0;												// portal ignored
	if ( hostFault == 7 && portal ) { p[0] = -portal[0]; p[1] = portal[1]; p[2] = portal[2]; p[3] = portal[3]; portal = p; }	// plane mirrored
	if ( hostFault == 8 ) { float t = zNear; zNear = zFar; zFar = t; }				// limits exchanged
	__real_idt3_rs_projection_depth( matrix, zNear, zFar, portal, axis, origin );
	if ( hostFault == 9 ) matrix[14] += 0.001f;										// one entry a hair off
	if ( hostFault == 10 && portal ) matrix[2] = 0;									// no tilt
	if ( hostFault == 11 ) matrix[6] = 0;											// no tilt, other part
}
