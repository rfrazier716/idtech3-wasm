/* Silent mixer stub for --negative-test: accepts every S_* call, returns
 * sequential handles on registration, and leaves mixed PCM silent. Must fail
 * every single oracle section. */
#include "host.h"

dma_t dma;
cvar_t *s_volume;
cvar_t *s_muted;
cvar_t *s_musicVolume;
cvar_t *s_doppler;
cvar_t *s_testsound;

static int nextHandle = 0;

void Oracle_TapClear( void ) {}
void Oracle_TapEnable( qboolean enable ) { (void)enable; }
int Oracle_TapCollect( oracle_tap_t *out, int max_out ) {
	(void)out; (void)max_out;
	return 0;
}
void Oracle_ResetStaticClock( void ) {}

void S_Init( void ) {
	s_volume = Cvar_Get( "s_volume", "0.8", 0 );
	s_musicVolume = Cvar_Get( "s_musicvolume", "0.25", 0 );
	s_muted = Cvar_Get( "s_muted", "0", 0 );
	s_doppler = Cvar_Get( "s_doppler", "1", 0 );
	s_testsound = Cvar_Get( "s_testsound", "0", 0 );
	SNDDMA_Init();
	nextHandle = 0;
}

void S_Shutdown( void ) {
	SNDDMA_Shutdown();
	nextHandle = 0;
}

void S_BeginRegistration( void ) {
	if ( nextHandle == 0 ) {
		nextHandle = 1;
	}
}

void S_DisableSounds( void ) {}

sfxHandle_t S_RegisterSound( const char *sample, qboolean compressed ) {
	(void)compressed;
	if ( !sample || !sample[0] ) {
		return 0;
	}
	return nextHandle++;
}

void S_StartSound( vec3_t origin, int entnum, int entchannel, sfxHandle_t sfx ) {
	(void)origin; (void)entnum; (void)entchannel; (void)sfx;
}
void S_StartLocalSound( sfxHandle_t sfx, int channelNum ) {
	(void)sfx; (void)channelNum;
}
void S_StartBackgroundTrack( const char *intro, const char *loop ) {
	(void)intro; (void)loop;
}
void S_StopBackgroundTrack( void ) {}
void S_RawSamples( int stream, int samples, int rate, int width, int channels,
				   const byte *data, float volume, int entityNum ) {
	(void)stream; (void)samples; (void)rate; (void)width;
	(void)channels; (void)data; (void)volume; (void)entityNum;
}
void S_StopAllSounds( void ) {}
void S_ClearLoopingSounds( qboolean killall ) { (void)killall; }
void S_AddLoopingSound( int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx ) {
	(void)entityNum; (void)origin; (void)velocity; (void)sfx;
}
void S_AddRealLoopingSound( int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx ) {
	(void)entityNum; (void)origin; (void)velocity; (void)sfx;
}
void S_StopLoopingSound( int entityNum ) { (void)entityNum; }
void S_Respatialize( int entityNum, const vec3_t origin, vec3_t axis[3], int inwater ) {
	(void)entityNum; (void)origin; (void)axis; (void)inwater;
}
void S_UpdateEntityPosition( int entityNum, const vec3_t origin ) {
	(void)entityNum; (void)origin;
}
void S_Update( void ) {}
void S_ClearSoundBuffer( void ) {}
void S_DisplayFreeMemory( void ) {}
void S_UpdateBackgroundTrack( void ) {}
