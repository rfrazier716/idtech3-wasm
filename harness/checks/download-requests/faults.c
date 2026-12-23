/* Sits between the caller and the Rust library (ld --wrap) and spoils one thing,
   to show that the comparison notices. hostFault 0 changes nothing. */
extern int	hostFault;

int __real_idt3_rs_sv_download_judge( const char *name, const char *referenced, int allow,
		const char *gameDir, int gamePaks, const char *missionDir, int missionPaks );
void __real_idt3_rs_sv_download_words( int code, const char *name, int pure,
		char *console, int consoleCap, char *message, int messageCap );

int __wrap_idt3_rs_sv_download_judge( const char *name, const char *referenced, int allow,
		const char *gameDir, int gamePaks, const char *missionDir, int missionPaks ) {
	if ( hostFault == 1 ) allow |= 1;	// switch ignored
	if ( hostFault == 2 ) missionDir = 0;	// Team Arena paks downloadable
	if ( hostFault == 3 ) gamePaks = 8;	// pak8 downloadable
	if ( hostFault == 4 ) allow &= ~4;	// UDP limit ignored
	if ( hostFault == 5 ) referenced = "";	// list ignored
	return __real_idt3_rs_sv_download_judge( name, referenced, allow, gameDir, gamePaks, missionDir, missionPaks );
}

void __wrap_idt3_rs_sv_download_words( int code, const char *name, int pure,
		char *console, int consoleCap, char *message, int messageCap ) {
	if ( hostFault == 6 ) pure = !pure;	// wrong advice when disabled
	if ( hostFault == 7 && code == 3 ) code = 2;	// Team Arena worded as id
	if ( hostFault == 8 && consoleCap > 8 ) consoleCap = 8;
	__real_idt3_rs_sv_download_words( code, name, pure, console, consoleCap, message, messageCap );
}
