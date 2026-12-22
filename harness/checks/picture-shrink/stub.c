/* A library that answers nothing, for the negative test. */
void *idt3_rs_halver_new( void ) { return 0; }
void idt3_rs_halver_halve( const void *halver, unsigned char *rgba, int width, int height, int content ) {}
void idt3_rs_picture_stretch( const unsigned char *from, int fromWidth, int fromHeight, unsigned char *to, int toWidth, int toHeight ) {}
