/* Sits between the C caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

void __real_idt3_rs_halver_halve( const void *halver, unsigned char *rgba, int width, int height, int content );
void __real_idt3_rs_picture_stretch( const unsigned char *from, int fromWidth, int fromHeight, unsigned char *to, int toWidth, int toHeight );

void __wrap_idt3_rs_halver_halve( const void *halver, unsigned char *rgba, int width, int height, int content ) {
	if ( hostFault == 1 && content == 0 ) content = 1;			/* colour halved as a normal map */
	if ( hostFault == 2 && content == 2 ) content = 1;			/* swizzle ignored */
	if ( hostFault == 3 && width > 1 ) width &= ~1;				/* odd-width row drift lost */
	if ( hostFault == 4 && ( width == 1 || height == 1 ) ) return;	/* thin pictures left alone */
	__real_idt3_rs_halver_halve( halver, rgba, width, height, content );
	if ( hostFault == 5 && content == 0 ) rgba[3] ^= 1;			/* alpha of the first pixel off */
}

void __wrap_idt3_rs_picture_stretch( const unsigned char *from, int fromWidth, int fromHeight, unsigned char *to, int toWidth, int toHeight ) {
	if ( hostFault == 6 && toHeight > 1 ) toHeight--;			/* last row not written */
	if ( hostFault == 7 ) { int t = fromWidth; fromWidth = fromHeight; fromHeight = t; }	/* sides swapped */
	__real_idt3_rs_picture_stretch( from, fromWidth, fromHeight, to, toWidth, toHeight );
}
