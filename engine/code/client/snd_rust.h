/*
 * idtech3-wasm: the Rust sound mixer (rust/audio + rust/formats::wav) as C sees it.
 * The other side is binder/src/audio.rs; keep the two in step.
 */
#ifndef SND_RUST_H
#define SND_RUST_H

#include <stddef.h>
#include <stdint.h>
#include "../qcommon/q_shared.h"
#include "../qcommon/qcommon.h"

typedef struct idt3_snd_engine_s idt3_snd_engine_t;

typedef struct {
	int32_t		sample_rate;
	int32_t		channels;
	int32_t		sample_bits;
	int32_t		is_float;
	int32_t		ring_frames;
	int32_t		submission_chunk;
} idt3_snd_spec_t;

typedef struct {
	float		master_volume;
	float		music_volume;
	int32_t		muted;
	int32_t		doppler;
	float		mix_ahead;
	float		mix_pre_step;
	int32_t		test_sound;
} idt3_snd_settings_t;

typedef struct {
	int32_t		channels;
	int32_t		sample_rate;
	int32_t		sample_width;
	int32_t		data_offset;
	int32_t		data_bytes;
	int32_t		frame_count;
	int32_t		resampled_frames;
} idt3_snd_wav_info_t;

typedef struct {
	int32_t		painted_from;
	int32_t		painted_to;
	int32_t		frames_mixed;
	int32_t		wrapped_reset;
} idt3_snd_report_t;

typedef struct {
	int32_t		kind;
	uint32_t	slot;
	uint32_t	sound_id;
	int32_t		entity;
	int32_t		ent_channel;
	int32_t		left_gain;
	int32_t		right_gain;
	int32_t		sample_pos;
	int32_t		sample_count;
	float		doppler_scale;
} idt3_snd_tap_t;

_Static_assert( sizeof( idt3_snd_spec_t ) == 24
	&& offsetof( idt3_snd_spec_t, submission_chunk ) == 20,
	"CSoundSpec in binder/src/audio.rs" );
_Static_assert( sizeof( idt3_snd_settings_t ) == 28
	&& offsetof( idt3_snd_settings_t, test_sound ) == 24,
	"CSoundSettings in binder/src/audio.rs" );
_Static_assert( sizeof( idt3_snd_wav_info_t ) == 28
	&& offsetof( idt3_snd_wav_info_t, resampled_frames ) == 24,
	"CWavInfo in binder/src/audio.rs" );
_Static_assert( sizeof( idt3_snd_report_t ) == 16
	&& offsetof( idt3_snd_report_t, wrapped_reset ) == 12,
	"CMixReport in binder/src/audio.rs" );
_Static_assert( sizeof( idt3_snd_tap_t ) == 40
	&& offsetof( idt3_snd_tap_t, doppler_scale ) == 36,
	"CTapEntry in binder/src/audio.rs" );

enum {
	IDT3_SND_ERR_OK = 0,
	IDT3_SND_ERR_NULL_ARG = 1,
	IDT3_SND_ERR_EMPTY_NAME = 2,
	IDT3_SND_ERR_NAME_TOO_LONG = 3,
	IDT3_SND_ERR_DIRECT_PLAYER_SOUND = 4,
	IDT3_SND_ERR_BANK_FULL = 5,
	IDT3_SND_ERR_BAD_ENTITY = 6,
	IDT3_SND_ERR_HANDLE_RANGE = 7,
	IDT3_SND_ERR_ZERO_LENGTH_LOOP = 8,
	IDT3_SND_ERR_INVALID_WAV = 9,
	IDT3_SND_ERR_INVALID_PCM = 10
};

enum {
	IDT3_SND_CODEC_WAV = 0,
	IDT3_SND_CODEC_OGG = 1,
	IDT3_SND_CODEC_OPUS = 2
};

enum {
	IDT3_SND_TAP_DYNAMIC = 0,
	IDT3_SND_TAP_LOOPED = 1,
	IDT3_SND_TAP_RAW_STREAM = 2
};

idt3_snd_engine_t	*idt3_rs_snd_new( const idt3_snd_spec_t *spec );
void				idt3_rs_snd_free( idt3_snd_engine_t *eng );
int					idt3_rs_snd_enable_session( idt3_snd_engine_t *eng );
void				idt3_rs_snd_suspend( idt3_snd_engine_t *eng );
void				idt3_rs_snd_flush( idt3_snd_engine_t *eng );

int					idt3_rs_snd_reserve( idt3_snd_engine_t *eng, const char *name,
						int *out_handle, int *needs_load );
int					idt3_rs_snd_probe_count( const char *name );
int					idt3_rs_snd_probe_entry( const char *name, int index,
						int *codec_out, int *fallback_out, char *path_buf, size_t path_cap );
int					idt3_rs_snd_parse_wav_header( const byte *data, size_t len,
						idt3_snd_wav_info_t *info_out );
int					idt3_rs_snd_install_wav( idt3_snd_engine_t *eng, int handle,
						const byte *data, size_t len, int now_ms,
						idt3_snd_wav_info_t *info_out );
int					idt3_rs_snd_install_pcm( idt3_snd_engine_t *eng, int handle,
						const byte *data, size_t len, int channels, int width,
						int rate, int frames, int now_ms );
int					idt3_rs_snd_install_encoded( idt3_snd_engine_t *eng, int handle,
						int codec, const byte *data, size_t len, int now_ms );
int					idt3_rs_snd_bg_open_encoded( idt3_snd_engine_t *eng, int codec,
						const byte *data, size_t len, int *rate_out, int *width_out,
						int *channels_out );
int					idt3_rs_snd_bg_read( idt3_snd_engine_t *eng, int max_bytes, byte *out );
void				idt3_rs_snd_bg_close( idt3_snd_engine_t *eng );
void				idt3_rs_snd_mark_missing( idt3_snd_engine_t *eng, int handle );

int					idt3_rs_snd_play_spatial( idt3_snd_engine_t *eng, const float *origin_opt,
						int entity, int ent_channel, int handle, int local,
						int now_ms, int *out_slot );
int					idt3_rs_snd_attach_loop( idt3_snd_engine_t *eng, int entity,
						const float *origin, const float *velocity, int handle,
						int frame_count, int doppler, int persistent );
void				idt3_rs_snd_halt_loop( idt3_snd_engine_t *eng, int entity );
void				idt3_rs_snd_prune_loops( idt3_snd_engine_t *eng, int kill_all );
int					idt3_rs_snd_move_entity( idt3_snd_engine_t *eng, int entity,
						const float *origin );
void				idt3_rs_snd_update_listener( idt3_snd_engine_t *eng, int entity,
						const float *origin, const float *axes9, int now_ms );

int					idt3_rs_snd_push_raw( idt3_snd_engine_t *eng, int stream, int frames,
						int rate, int width, int channels, const byte *data, size_t data_len,
						float volume, int entity, const idt3_snd_settings_t *settings );
void				idt3_rs_snd_reset_raw( idt3_snd_engine_t *eng, int stream );
int					idt3_rs_snd_raw_end( const idt3_snd_engine_t *eng, int stream );
int					idt3_rs_snd_music_pull_frames( idt3_snd_engine_t *eng, int rate,
						int width, int channels, size_t max_bytes );

void				idt3_rs_snd_step_dma( idt3_snd_engine_t *eng, int now_ms, int dma_pos,
						float avi_fps, int linear_frames, const idt3_snd_settings_t *settings,
						byte *ring_buf, size_t ring_bytes, int record_tap,
						idt3_snd_report_t *report_out );
const byte			*idt3_rs_snd_avi_pcm( const idt3_snd_engine_t *eng, size_t *len_out );
const idt3_snd_tap_t *idt3_rs_snd_tap_entries( const idt3_snd_engine_t *eng, size_t *count_out );
void				idt3_rs_snd_info( const idt3_snd_engine_t *eng, int *sound_time,
						int *painted_time, int *num_sfx, int *total_frames );
int					idt3_rs_snd_asset_info( const idt3_snd_engine_t *eng, int index,
						int *frames_out, int *loaded_out, char *name_buf, size_t name_cap );
int					idt3_rs_snd_active_voice( const idt3_snd_engine_t *eng, int slot,
						int *left_out, int *right_out, int *handle_out );

#endif
