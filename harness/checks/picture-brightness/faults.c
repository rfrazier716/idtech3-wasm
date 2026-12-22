/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void *__real_idt3_rs_brightness_new( float gamma, float intensity );
void __real_idt3_rs_brightness_ramp( const void *setting, unsigned char *ramp );
void __real_idt3_rs_brightness_screen( const void *setting, unsigned char *bytes, int count );
void __real_idt3_rs_brightness_picture( const void *setting, unsigned char *rgba, int pixels, int mipmapped, int displayGamma );

void *__wrap_idt3_rs_brightness_new( float gamma, float intensity ) {
	if ( hostFault == 1 ) gamma += 0.01f;			/* gamma a little off */
	if ( hostFault == 2 ) intensity = 1;			/* intensity ignored */
	if ( hostFault == 3 ) gamma = 1;				/* gamma ignored */
	return __real_idt3_rs_brightness_new( gamma, intensity );
}

void __wrap_idt3_rs_brightness_ramp( const void *setting, unsigned char *ramp ) {
	__real_idt3_rs_brightness_ramp( setting, ramp );
	if ( hostFault == 4 && ramp[200] < 255 ) ramp[200]++;	/* one step of the ramp off */
}

void __wrap_idt3_rs_brightness_screen( const void *setting, unsigned char *bytes, int count ) {
	if ( hostFault == 5 ) count--;					/* last byte left alone */
	__real_idt3_rs_brightness_screen( setting, bytes, count );
}

void __wrap_idt3_rs_brightness_picture( const void *setting, unsigned char *rgba, int pixels, int mipmapped, int displayGamma ) {
	unsigned char alpha = rgba[3];
	if ( hostFault == 6 ) mipmapped = !mipmapped;		/* lift on the wrong pictures */
	if ( hostFault == 7 ) displayGamma = !displayGamma;	/* gamma twice or never */
	if ( hostFault == 8 ) pixels--;					/* last pixel left alone */
	__real_idt3_rs_brightness_picture( setting, rgba, pixels, mipmapped, displayGamma );
	if ( hostFault == 9 ) rgba[3] = alpha ^ 1;		/* alpha touched */
}
