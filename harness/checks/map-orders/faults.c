/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
extern int hostFault;

int __real_idt3_rs_sv_map_order( const char *command, int *gametype );

int __wrap_idt3_rs_sv_map_order( const char *command, int *gametype ) {
	int order;
	if ( hostFault == 1 && command && !strcmp( command, "DevMap" ) ) command = "map";	// case kept
	if ( hostFault == 2 && command && ( command[0] == 'S' || command[1] == 'P' ) ) command = "map";	// prefix case kept
	order = __real_idt3_rs_sv_map_order( command, gametype );
	if ( hostFault == 3 && ( order & 1 ) ) order &= ~2;	// no cheats in single player
	if ( hostFault == 4 && !( order & 1 ) && ( order & 2 ) ) order &= ~4;	// devmap keeps bots
	if ( hostFault == 5 && ( order & 8 ) && *gametype == 0 ) order &= ~8;	// single player kept
	if ( hostFault == 6 && ( order & 1 ) ) order &= ~4;	// spmap keeps bots
	if ( hostFault == 7 && ( order & 8 ) && *gametype == 2 ) *gametype = 3;	// wrong gametype
	if ( hostFault == 8 && ( order & 1 ) ) order &= ~1, order |= 8;	// warmup and seats untouched
	return order;
}
