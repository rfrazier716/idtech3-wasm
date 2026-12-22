/* A library that answers nothing, for the negative test. */
#include <string.h>

void *idt3_rs_brightness_new( float gamma, float intensity ) { return 0; }
void idt3_rs_brightness_free( void *setting ) {}
void idt3_rs_brightness_ramp( const void *setting, unsigned char *ramp ) { memset( ramp, 0, 256 ); }
void idt3_rs_brightness_screen( const void *setting, unsigned char *bytes, int count ) {}
void idt3_rs_brightness_picture( const void *setting, unsigned char *rgba, int pixels, int mipmapped, int displayGamma ) {}
