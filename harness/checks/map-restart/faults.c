/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
#include <string.h>
extern int hostFault;

int __real_idt3_rs_sv_map_restart( int sameFrame, int running, int pending, const char *delayArg, int warmup, int changed, int time, int *restartTime, int *delay );

int __wrap_idt3_rs_sv_map_restart( int sameFrame, int running, int pending, const char *delayArg, int warmup, int changed, int time, int *restartTime, int *delay ) {
	int order;
	if ( hostFault == 1 ) pending = 0;	// a countdown does not stop another restart
	if ( hostFault == 2 && delayArg && delayArg[0] == ' ' ) delayArg = "0";	// padding unread
	order = __real_idt3_rs_sv_map_restart( sameFrame, running, pending, delayArg, warmup, changed, time, restartTime, delay );
	if ( hostFault == 3 && order == 2 ) *restartTime += 1000;	// off by a second
	if ( hostFault == 4 && order == 4 && changed ) order = 3;	// (changed already respawns) no-op guard
	if ( hostFault == 4 && order == 3 ) order = 4;	// changed variables restart in place
	if ( hostFault == 5 && order == 4 && *delay == 5 ) *delay = 0;	// default delay lost
	if ( hostFault == 6 && order == 2 && *delay < 0 ) order = 4;	// negative delay ignored
	if ( hostFault == 7 && order == 1 ) order = 0;	// silent when not running
	if ( hostFault == 8 && order == 2 ) order = 4;	// delay ignored
	return order;
}
