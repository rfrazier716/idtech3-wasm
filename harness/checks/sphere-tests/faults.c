/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_spheres_touch( const float *at1, float radius1, const float *at2, float radius2 );
void __real_idt3_rs_spheres_around( const float *at1, float radius1, const float *at2, float radius2, float *at, float *radius );

int __wrap_idt3_rs_spheres_touch( const float *at1, float radius1, const float *at2, float radius2 ) {
	float p[3] = { at1[0], at1[1], at1[2] };
	if ( hostFault == 1 ) radius1 *= 1.01f;								// reach 1% long
	if ( hostFault == 2 ) p[2] = at2[2];									// height ignored
	if ( hostFault == 3 ) { radius1 = radius1 < 0 ? -radius1 : radius1;	// negative reach taken as positive
		radius2 = radius2 < 0 ? -radius2 : radius2; }
	if ( hostFault == 4 ) { float d = 0, r = radius1 + radius2; int i;	// touching does not count
		for ( i = 0; i < 3; i++ ) d += ( p[i] - at2[i] ) * ( p[i] - at2[i] );
		return d < r * r; }
	return __real_idt3_rs_spheres_touch( p, radius1, at2, radius2 );
}

void __wrap_idt3_rs_spheres_around( const float *at1, float radius1, const float *at2, float radius2, float *at, float *radius ) {
	__real_idt3_rs_spheres_around( at1, radius1, at2, radius2, at, radius );
	if ( hostFault == 5 ) *radius = radius1 > radius2 ? radius1 : radius2;	// only the larger reach
	if ( hostFault == 6 ) at[2] = at1[2];									// height not averaged
	if ( hostFault == 7 ) *radius += 0.001f * *radius;						// a bit too large
	if ( hostFault == 8 ) *radius = radius1 < radius2 ? *radius - radius2 + radius1 : *radius;	// smaller reach used
}
