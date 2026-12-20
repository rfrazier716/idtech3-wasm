/* Below-API tap for the C reference software mixer (wraps S_PaintChannels). */
#include "host.h"

extern sfx_t s_knownSfx[];

qboolean S_AL_Init( soundInterface_t *si ) {
	(void)si;
	return qfalse;
}

#define MAX_TAP_ENTRIES 4096
static oracle_tap_t	tapEntries[MAX_TAP_ENTRIES];
static int			tapCount = 0;
static qboolean		tapEnabled = qfalse;

void Oracle_TapClear( void ) {
	tapCount = 0;
}

void Oracle_TapEnable( qboolean enable ) {
	tapEnabled = enable;
}

int Oracle_TapCollect( oracle_tap_t *out, int max_out ) {
	int n = tapCount < max_out ? tapCount : max_out;
	if ( n > 0 ) {
		memcpy( out, tapEntries, (size_t)n * sizeof( oracle_tap_t ) );
	}
	return n;
}

void Oracle_ResetStaticClock( void ) {}

static void PushTap( const oracle_tap_t *e ) {
	if ( tapCount < MAX_TAP_ENTRIES ) {
		tapEntries[tapCount++] = *e;
	}
}

void __real_S_PaintChannels( int endtime );

void __wrap_S_PaintChannels( int endtime ) {
	if ( tapEnabled && s_paintedtime < endtime ) {
		int cur = s_paintedtime;
		int snd_vol = s_muted->integer ? 0 : (int)( s_volume->value * 255 );

		tapCount = 0;
		while ( cur < endtime ) {
			int end = endtime;
			int stream, i;
			if ( endtime - cur > PAINTBUFFER_SIZE ) {
				end = cur + PAINTBUFFER_SIZE;
			}

			for ( stream = 0; stream < MAX_RAW_STREAMS; stream++ ) {
				if ( s_rawend[stream] >= cur ) {
					int stop = ( end < s_rawend[stream] ) ? end : s_rawend[stream];
					int count = stop - cur;
					if ( count > 0 ) {
						oracle_tap_t e;
						memset( &e, 0, sizeof( e ) );
						e.kind = 2;
						e.slot = (uint32_t)stream;
						e.sound_id = (uint32_t)stream;
						e.entity = -1;
						e.ent_channel = 0;
						e.left_gain = 0;
						e.right_gain = 0;
						e.sample_pos = cur;
						e.sample_count = count;
						e.doppler_scale = 1.0f;
						PushTap( &e );
					}
				}
			}

			for ( i = 0; i < MAX_CHANNELS; i++ ) {
				channel_t *ch = &s_channels[i];
				sfx_t *sc = ch->thesfx;
				int sampleOffset, count;
				if ( !sc || ( ch->leftvol < 0.25 && ch->rightvol < 0.25 ) ) {
					continue;
				}
				if ( !sc->soundData || sc->soundLength == 0 ) {
					continue;
				}
				sampleOffset = cur - ch->startSample;
				count = end - cur;
				if ( sampleOffset + count > sc->soundLength ) {
					count = sc->soundLength - sampleOffset;
				}
				if ( count > 0 ) {
					oracle_tap_t e;
					e.kind = 0;
					e.slot = (uint32_t)i;
					e.sound_id = (uint32_t)( sc - s_knownSfx );
					e.entity = ch->entnum;
					e.ent_channel = ch->entchannel;
					e.left_gain = ch->leftvol * snd_vol;
					e.right_gain = ch->rightvol * snd_vol;
					e.sample_pos = sampleOffset;
					e.sample_count = count;
					e.doppler_scale = 1.0f;
					PushTap( &e );
				}
			}

			for ( i = 0; i < numLoopChannels; i++ ) {
				channel_t *ch = &loop_channels[i];
				sfx_t *sc = ch->thesfx;
				int ltime = cur;
				if ( !sc || ( !ch->leftvol && !ch->rightvol ) ) {
					continue;
				}
				if ( !sc->soundData || sc->soundLength == 0 ) {
					continue;
				}
				do {
					int sampleOffset = ltime % sc->soundLength;
					int count = end - ltime;
					if ( sampleOffset + count > sc->soundLength ) {
						count = sc->soundLength - sampleOffset;
					}
					if ( count > 0 ) {
						oracle_tap_t e;
						e.kind = 1;
						e.slot = (uint32_t)i;
						e.sound_id = (uint32_t)( sc - s_knownSfx );
						e.entity = -1;
						e.ent_channel = 0;
						e.left_gain = ch->leftvol * snd_vol;
						e.right_gain = ch->rightvol * snd_vol;
						e.sample_pos = sampleOffset;
						e.sample_count = count;
						e.doppler_scale = ch->doppler ? ch->dopplerScale : 1.0f;
						PushTap( &e );
						ltime += count;
					}
				} while ( ltime < end );
			}

			cur = end;
		}
	}
	__real_S_PaintChannels( endtime );
}
