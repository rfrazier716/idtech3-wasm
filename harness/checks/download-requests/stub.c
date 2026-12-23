/* A library that does nothing, for the negative test: every request may be served,
   and every refusal has no words. */
int idt3_rs_sv_download_judge( const char *name, const char *referenced, int allow,
		const char *gameDir, int gamePaks, const char *missionDir, int missionPaks ) { return 0; }
void idt3_rs_sv_download_words( int code, const char *name, int pure,
		char *console, int consoleCap, char *message, int messageCap ) {
	console[0] = message[0] = 0;
}
