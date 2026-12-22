/* Fault injection between snd_rust.c and libidt3_binder.a (--wrap=idt3_rs_snd_*).
 * Each hostFault number spoils one specific sound behavior; check.py --negative-test
 * proves every single fault is caught. */
#include "host.h"
#include "client/snd_rust.h"

#define WRAP( ret, name, params ) \
	ret __real_##name params; \
	ret __wrap_##name params

WRAP( void, idt3_rs_snd_step_dma, ( idt3_snd_engine_t *eng, int now_ms, int dma_pos,
									float avi_fps, int linear_frames,
									const idt3_snd_settings_t *settings,
									byte *ring_buf, size_t ring_bytes, int record_tap,
									idt3_snd_report_t *report_out ) ) {
	idt3_snd_settings_t mod = *settings;
	if ( hostFault == 1 ) {
		/* Silent mixer fault: mix normally in state, then zero out PCM output. */
		__real_idt3_rs_snd_step_dma( eng, now_ms, dma_pos, avi_fps, linear_frames,
			settings, ring_buf, ring_bytes, record_tap, report_out );
		if ( ring_buf && ring_bytes > 0 ) {
			memset( ring_buf, 0, ring_bytes );
		}
		return;
	}
	if ( hostFault == 2 ) mod.muted = 0;           /* Ignore mute */
	if ( hostFault == 3 ) mod.master_volume = 1.0f; /* Ignore s_volume */
	if ( hostFault == 4 ) mod.test_sound = 0;      /* Ignore s_testsound */
	__real_idt3_rs_snd_step_dma( eng, now_ms, dma_pos, avi_fps, linear_frames,
		&mod, ring_buf, ring_bytes, record_tap, report_out );
	if ( hostFault == 5 && ring_buf && ring_bytes >= 4 && dma.channels == 2 && dma.samplebits == 16 ) {
		/* Swap stereo left/right output channels. */
		size_t i;
		for ( i = 0; i + 3 < ring_bytes; i += 4 ) {
			byte t0 = ring_buf[i], t1 = ring_buf[i + 1];
			ring_buf[i] = ring_buf[i + 2];
			ring_buf[i + 1] = ring_buf[i + 3];
			ring_buf[i + 2] = t0;
			ring_buf[i + 3] = t1;
		}
	}
}

WRAP( int, idt3_rs_snd_reserve, ( idt3_snd_engine_t *eng, const char *name,
								  int *out_handle, int *needs_load ) ) {
	if ( hostFault == 6 && name && name[0] == '*' ) {
		*out_handle = 1;
		*needs_load = 0;
		return IDT3_SND_ERR_OK;
	}
	return __real_idt3_rs_snd_reserve( eng, name, out_handle, needs_load );
}

WRAP( int, idt3_rs_snd_install_wav, ( idt3_snd_engine_t *eng, int handle,
									  const byte *data, size_t len, int now_ms,
									  idt3_snd_wav_info_t *info_out ) ) {
	if ( hostFault == 7 ) {
		return IDT3_SND_ERR_INVALID_WAV;
	}
	return __real_idt3_rs_snd_install_wav( eng, handle, data, len, now_ms, info_out );
}

WRAP( int, idt3_rs_snd_parse_wav_header, ( const byte *data, size_t len,
										   idt3_snd_wav_info_t *info_out ) ) {
	if ( hostFault == 8 ) {
		return IDT3_SND_ERR_INVALID_WAV;
	}
	return __real_idt3_rs_snd_parse_wav_header( data, len, info_out );
}

WRAP( int, idt3_rs_snd_play_spatial, ( idt3_snd_engine_t *eng, const float *origin_opt,
									   int entity, int ent_channel, int handle, int local,
									   int now_ms, int *out_slot ) ) {
	if ( hostFault == 9 ) local = 1;              /* Treat all sounds as local full-vol */
	if ( hostFault == 10 ) {
		/* Break 50ms duplicate suppression. The offset has to grow: the same
		 * offset on every start leaves the distances between starts alone. */
		static int skew;
		now_ms += skew += 100;
	}
	if ( hostFault == 11 && ent_channel == 6 ) ent_channel = 0; /* Break announcer protection */
	return __real_idt3_rs_snd_play_spatial( eng, origin_opt, entity, ent_channel, handle,
		local, now_ms, out_slot );
}

WRAP( int, idt3_rs_snd_attach_loop, ( idt3_snd_engine_t *eng, int entity,
									  const float *origin, const float *velocity,
									  int handle, int frame_count, int doppler,
									  int persistent ) ) {
	if ( hostFault == 12 ) doppler = 0;           /* Disable Doppler */
	if ( hostFault == 13 ) persistent = 0;        /* Break ambient loop persistence */
	return __real_idt3_rs_snd_attach_loop( eng, entity, origin, velocity, handle,
		frame_count, doppler, persistent );
}

WRAP( void, idt3_rs_snd_halt_loop, ( idt3_snd_engine_t *eng, int entity ) ) {
	if ( hostFault == 14 ) return;
	__real_idt3_rs_snd_halt_loop( eng, entity );
}

WRAP( void, idt3_rs_snd_prune_loops, ( idt3_snd_engine_t *eng, int kill_all ) ) {
	if ( hostFault == 15 ) kill_all = 1;          /* Over-clear ambient loops */
	__real_idt3_rs_snd_prune_loops( eng, kill_all );
}

WRAP( int, idt3_rs_snd_move_entity, ( idt3_snd_engine_t *eng, int entity,
									  const float *origin ) ) {
	if ( hostFault == 16 ) return IDT3_SND_ERR_OK;
	return __real_idt3_rs_snd_move_entity( eng, entity, origin );
}

WRAP( void, idt3_rs_snd_update_listener, ( idt3_snd_engine_t *eng, int entity,
										   const float *origin, const float *axes9,
										   int now_ms ) ) {
	if ( hostFault == 17 ) return;
	__real_idt3_rs_snd_update_listener( eng, entity, origin, axes9, now_ms );
}

WRAP( int, idt3_rs_snd_push_raw, ( idt3_snd_engine_t *eng, int stream, int frames,
								   int rate, int width, int channels,
								   const byte *data, size_t data_len,
								   float volume, int entity,
								   const idt3_snd_settings_t *settings ) ) {
	if ( hostFault == 18 ) return 0;              /* Drop raw stream samples */
	return __real_idt3_rs_snd_push_raw( eng, stream, frames, rate, width, channels,
		data, data_len, volume, entity, settings );
}

WRAP( void, idt3_rs_snd_flush, ( idt3_snd_engine_t *eng ) ) {
	if ( hostFault == 19 ) return;
	__real_idt3_rs_snd_flush( eng );
}

WRAP( const byte *, idt3_rs_snd_avi_pcm, ( const idt3_snd_engine_t *eng, size_t *len_out ) ) {
	if ( hostFault == 20 ) {
		if ( len_out ) *len_out = 0;
		return NULL;
	}
	return __real_idt3_rs_snd_avi_pcm( eng, len_out );
}
