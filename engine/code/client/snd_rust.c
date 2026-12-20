/*
 * idtech3-wasm: the S_* sound interface on top of rust/audio + rust/formats.
 * Replaces snd_main.c, snd_dma.c, snd_mix.c, snd_mem.c, snd_adpcm.c,
 * snd_wavelet.c, snd_altivec.c, snd_codec.c, snd_codec_wav.c, snd_openal.c,
 * and qal.c, which stay in engine/code/client/ as the reference.
 *
 * What stays here: C cvars, console commands (play/music/stopmusic/s_list/
 * s_stop/s_info), FS file reads and Ogg Vorbis/Opus compressed decoders until
 * Phase 8.3/9, Com_Error after Rust returns, AVI audio frame delivery, and
 * SDL2 audio device output/capture via SNDDMA_*.
 */

#include "client.h"
#include "snd_codec.h"
#include "snd_local.h"
#include "snd_public.h"
#include "snd_rust.h"

dma_t	dma;
int		s_soundtime;
int		s_rawend[MAX_RAW_STREAMS];
static int	s_synced_rawend0 = 0;

cvar_t	*s_volume;
cvar_t	*s_muted;
cvar_t	*s_musicVolume;
cvar_t	*s_doppler;
cvar_t	*s_backend;
cvar_t	*s_muteWhenMinimized;
cvar_t	*s_muteWhenUnfocused;
cvar_t	*s_testsound;
static cvar_t	*s_show;
static cvar_t	*s_mixahead;
static cvar_t	*s_mixPreStep;

static idt3_snd_engine_t	*snd_engine = NULL;
static qboolean				snd_started = qfalse;
static qboolean				snd_tap_enabled = qfalse;

typedef struct {
	qboolean		active;
	qboolean		is_wav;
	fileHandle_t	wav_file;
	int				wav_pos;
	int				wav_size;
	int				rate;
	int				width;
	int				channels;
	snd_stream_t	*codec_stream;
} bg_track_t;

static bg_track_t	bg_track;
static char			bg_loop_name[MAX_QPATH];

/* Oracle inspection hooks (not called in normal play). */
idt3_snd_engine_t *S_Rust_GetEngine( void ) {
	return snd_engine;
}

void S_Rust_SetTapEnabled( qboolean enabled ) {
	snd_tap_enabled = enabled;
}

static void SyncLegacyStreamGlobals( void ) {
	if ( !snd_engine ) {
		s_soundtime = 0;
		s_rawend[0] = 0;
		s_synced_rawend0 = 0;
		return;
	}
	idt3_rs_snd_info( snd_engine, &s_soundtime, NULL, NULL, NULL );
	s_synced_rawend0 = s_rawend[0];
}
static void ReadSettings( idt3_snd_settings_t *out ) {
	out->master_volume = s_volume ? s_volume->value : 0.8f;
	out->music_volume = s_musicVolume ? s_musicVolume->value : 0.25f;
	out->muted = ( s_muted && s_muted->integer ) ? 1 : 0;
	out->doppler = ( s_doppler && s_doppler->integer ) ? 1 : 0;
	out->mix_ahead = s_mixahead ? s_mixahead->value : 0.2f;
	out->mix_pre_step = s_mixPreStep ? s_mixPreStep->value : 0.05f;
	out->test_sound = ( s_testsound && s_testsound->integer ) ? 1 : 0;
}

#if defined(USE_CODEC_VORBIS) || defined(USE_CODEC_OPUS)
snd_stream_t *S_CodecUtilOpen( const char *filename, snd_codec_t *codec ) {
	snd_stream_t	*stream;
	fileHandle_t	hnd;
	int				length;

	length = FS_FOpenFileRead( filename, &hnd, qtrue );
	if ( !hnd ) {
		Com_DPrintf( "Can't read sound file %s\n", filename );
		return NULL;
	}

	stream = Z_Malloc( sizeof( snd_stream_t ) );
	if ( !stream ) {
		FS_FCloseFile( hnd );
		return NULL;
	}

	stream->codec = codec;
	stream->file = hnd;
	stream->length = length;
	return stream;
}

void S_CodecUtilClose( snd_stream_t **stream ) {
	FS_FCloseFile( (*stream)->file );
	Z_Free( *stream );
	*stream = NULL;
}
#endif

static qboolean LoadSoundIntoSlot( int handle, const char *name ) {
	int		count = idt3_rs_snd_probe_count( name );
	int		i;
	int		now_ms = Com_Milliseconds();

	for ( i = 0; i < count; i++ ) {
		int		codec = 0;
		int		is_fallback = 0;
		char	probe_path[MAX_QPATH];

		if ( !idt3_rs_snd_probe_entry( name, i, &codec, &is_fallback, probe_path, sizeof( probe_path ) ) ) {
			continue;
		}

		if ( codec == IDT3_SND_CODEC_WAV ) {
			void	*file_buf = NULL;
			int		file_len = FS_ReadFile( probe_path, &file_buf );
			if ( file_len <= 0 || !file_buf ) {
				if ( file_buf ) {
					FS_FreeFile( file_buf );
				}
				continue;
			}
			idt3_snd_wav_info_t info;
			int err = idt3_rs_snd_install_wav( snd_engine, handle, (const byte *)file_buf,
				(size_t)file_len, now_ms, &info );
			FS_FreeFile( file_buf );
			if ( err == IDT3_SND_ERR_OK ) {
				if ( is_fallback ) {
					Com_DPrintf( S_COLOR_YELLOW "WARNING: %s not present, using %s instead\n",
						name, probe_path );
				}
				if ( info.sample_width == 1 ) {
					Com_DPrintf( S_COLOR_YELLOW "WARNING: %s is a 8 bit audio file\n", name );
				}
				if ( info.sample_rate != 22050 ) {
					Com_DPrintf( S_COLOR_YELLOW "WARNING: %s is not a 22kHz audio file\n", name );
				}
				return qtrue;
			}
			Com_Printf( S_COLOR_RED "ERROR: Incorrect/unsupported format in \"%s\"\n", probe_path );
			continue;
		}
#ifdef USE_CODEC_VORBIS
		if ( codec == IDT3_SND_CODEC_OGG ) {
			snd_info_t	info;
			void		*pcm = S_OGG_CodecLoad( probe_path, &info );
			if ( pcm ) {
				int err = idt3_rs_snd_install_pcm( snd_engine, handle,
					(const byte *)pcm + info.dataofs, (size_t)info.size,
					info.channels, info.width, info.rate, info.samples, now_ms );
				Hunk_FreeTempMemory( pcm );
				if ( err == IDT3_SND_ERR_OK ) {
					if ( is_fallback ) {
						Com_DPrintf( S_COLOR_YELLOW "WARNING: %s not present, using %s instead\n",
							name, probe_path );
					}
					return qtrue;
				}
			}
			continue;
		}
#endif
#ifdef USE_CODEC_OPUS
		if ( codec == IDT3_SND_CODEC_OPUS ) {
			snd_info_t	info;
			void		*pcm = S_OggOpus_CodecLoad( probe_path, &info );
			if ( pcm ) {
				int err = idt3_rs_snd_install_pcm( snd_engine, handle,
					(const byte *)pcm + info.dataofs, (size_t)info.size,
					info.channels, info.width, info.rate, info.samples, now_ms );
				Hunk_FreeTempMemory( pcm );
				if ( err == IDT3_SND_ERR_OK ) {
					if ( is_fallback ) {
						Com_DPrintf( S_COLOR_YELLOW "WARNING: %s not present, using %s instead\n",
							name, probe_path );
					}
					return qtrue;
				}
			}
			continue;
		}
#endif
	}

	Com_Printf( S_COLOR_YELLOW "WARNING: Failed to load sound %s!\n", name );
	idt3_rs_snd_mark_missing( snd_engine, handle );
	return qfalse;
}

static void CloseBackgroundStream( void ) {
	if ( !bg_track.active ) {
		return;
	}
	if ( bg_track.is_wav ) {
		if ( bg_track.wav_file ) {
			FS_FCloseFile( bg_track.wav_file );
		}
	} else if ( bg_track.codec_stream ) {
		bg_track.codec_stream->codec->close( bg_track.codec_stream );
	}
	Com_Memset( &bg_track, 0, sizeof( bg_track ) );
}

static qboolean OpenWavStream( const char *path ) {
	fileHandle_t		fh = 0;
	int					file_len = FS_FOpenFileRead( path, &fh, qtrue );
	byte				hdr[4096];
	int					hdr_read;
	idt3_snd_wav_info_t	info;
	int					err;

	if ( !fh || file_len <= 0 ) {
		if ( fh ) {
			FS_FCloseFile( fh );
		}
		return qfalse;
	}

	hdr_read = file_len < (int)sizeof( hdr ) ? file_len : (int)sizeof( hdr );
	hdr_read = FS_Read( hdr, hdr_read, fh );
	err = idt3_rs_snd_parse_wav_header( hdr, (size_t)hdr_read, &info );
	if ( err != IDT3_SND_ERR_OK && file_len > (int)sizeof( hdr ) ) {
		int big_cap = file_len < 65536 ? file_len : 65536;
		byte *big = Z_Malloc( big_cap );
		FS_Seek( fh, 0, FS_SEEK_SET );
		hdr_read = FS_Read( big, big_cap, fh );
		err = idt3_rs_snd_parse_wav_header( big, (size_t)hdr_read, &info );
		Z_Free( big );
	}
	if ( err != IDT3_SND_ERR_OK ) {
		FS_FCloseFile( fh );
		return qfalse;
	}

	FS_Seek( fh, info.data_offset, FS_SEEK_SET );
	bg_track.active = qtrue;
	bg_track.is_wav = qtrue;
	bg_track.wav_file = fh;
	bg_track.wav_pos = 0;
	{
		int avail = file_len - info.data_offset;
		if ( avail < 0 ) {
			avail = 0;
		}
		bg_track.wav_size = ( info.data_bytes >= 0 && info.data_bytes < avail )
			? info.data_bytes : avail;
	}
	bg_track.rate = info.sample_rate;
	bg_track.width = info.sample_width;
	bg_track.channels = info.channels;
	bg_track.codec_stream = NULL;
	return qtrue;
}

static void OpenBackgroundStream( const char *filename ) {
	int	count;
	int	i;

	CloseBackgroundStream();
	count = idt3_rs_snd_probe_count( filename );

	for ( i = 0; i < count; i++ ) {
		int		codec = 0;
		int		is_fallback = 0;
		char	probe_path[MAX_QPATH];

		if ( !idt3_rs_snd_probe_entry( filename, i, &codec, &is_fallback, probe_path, sizeof( probe_path ) ) ) {
			continue;
		}

		if ( codec == IDT3_SND_CODEC_WAV ) {
			if ( OpenWavStream( probe_path ) ) {
				if ( is_fallback ) {
					Com_DPrintf( S_COLOR_YELLOW "WARNING: %s not present, using %s instead\n",
						filename, probe_path );
				}
				break;
			}
			continue;
		}
#ifdef USE_CODEC_VORBIS
		if ( codec == IDT3_SND_CODEC_OGG ) {
			snd_stream_t *s = S_OGG_CodecOpenStream( probe_path );
			if ( s ) {
				bg_track.active = qtrue;
				bg_track.is_wav = qfalse;
				bg_track.rate = s->info.rate;
				bg_track.width = s->info.width;
				bg_track.channels = s->info.channels;
				bg_track.codec_stream = s;
				break;
			}
			continue;
		}
#endif
#ifdef USE_CODEC_OPUS
		if ( codec == IDT3_SND_CODEC_OPUS ) {
			snd_stream_t *s = S_OggOpus_CodecOpenStream( probe_path );
			if ( s ) {
				bg_track.active = qtrue;
				bg_track.is_wav = qfalse;
				bg_track.rate = s->info.rate;
				bg_track.width = s->info.width;
				bg_track.channels = s->info.channels;
				bg_track.codec_stream = s;
				break;
			}
			continue;
		}
#endif
	}

	if ( !bg_track.active ) {
		Com_Printf( S_COLOR_YELLOW "WARNING: couldn't open music file %s\n", filename );
		return;
	}

	if ( bg_track.channels != 2 || bg_track.rate != 22050 ) {
		Com_Printf( S_COLOR_YELLOW "WARNING: music file %s is not 22k stereo\n", filename );
	}
}

/* ========================================================================= */
/* Public S_* API (engine/code/client/snd_public.h)                          */
/* ========================================================================= */

void S_SoundInfo( void ) {
	Com_Printf( "----- Sound Info -----\n" );
	if ( !snd_started ) {
		Com_Printf( "sound system not started\n" );
	} else {
		Com_Printf( "%5d channels\n", dma.channels );
		Com_Printf( "%5d samples\n", dma.samples );
		Com_Printf( "%5d samplebits (%s)\n", dma.samplebits, dma.isfloat ? "float" : "int" );
		Com_Printf( "%5d submission_chunk\n", dma.submission_chunk );
		Com_Printf( "%5d speed\n", dma.speed );
		Com_Printf( "%p dma buffer\n", dma.buffer );
		if ( bg_track.active ) {
			Com_Printf( "Background file: %s\n", bg_loop_name );
		} else {
			Com_Printf( "No background file.\n" );
		}
	}
	Com_Printf( "----------------------\n" );
}

void S_DisplayFreeMemory( void ) {
	int	total_frames = 0;
	if ( snd_engine ) {
		idt3_rs_snd_info( snd_engine, NULL, NULL, NULL, &total_frames );
	}
	Com_Printf( "Rust sound bank: %d frames resident\n", total_frames );
}

void S_SoundList( void ) {
	int	num_sfx = 0;
	int	total = 0;
	int	i;

	if ( !snd_engine ) {
		return;
	}
	idt3_rs_snd_info( snd_engine, NULL, NULL, &num_sfx, NULL );
	for ( i = 0; i < num_sfx; i++ ) {
		int		frames = 0;
		int		loaded = 0;
		char	name[MAX_QPATH];
		if ( idt3_rs_snd_asset_info( snd_engine, i, &frames, &loaded, name, sizeof( name ) ) ) {
			total += frames;
			Com_Printf( "%6i[16bit] : %s[%s]\n", frames, name,
				loaded ? "resident " : "paged out" );
		}
	}
	Com_Printf( "Total resident: %i\n", total );
	S_DisplayFreeMemory();
}

void S_BeginRegistration( void ) {
	if ( !snd_engine ) {
		return;
	}
	if ( idt3_rs_snd_enable_session( snd_engine ) ) {
		S_RegisterSound( "sound/feedback/hit.wav", qfalse );
	}
}

void S_DisableSounds( void ) {
	S_StopAllSounds();
	if ( snd_engine ) {
		idt3_rs_snd_suspend( snd_engine );
	}
}

sfxHandle_t S_RegisterSound( const char *name, qboolean compressed ) {
	int	handle = 0;
	int	needs_load = 0;
	int	err;

	(void)compressed;

	if ( !snd_started || !snd_engine ) {
		return 0;
	}
	if ( !name ) {
		Com_Error( ERR_FATAL, "Sound name is NULL" );
		return 0;
	}

	err = idt3_rs_snd_reserve( snd_engine, name, &handle, &needs_load );
	if ( err != IDT3_SND_ERR_OK ) {
		switch ( err ) {
		case IDT3_SND_ERR_EMPTY_NAME:
			Com_Printf( S_COLOR_YELLOW "WARNING: Sound name is empty\n" );
			return 0;
		case IDT3_SND_ERR_NAME_TOO_LONG:
			Com_Printf( S_COLOR_YELLOW "WARNING: Sound name is too long: %s\n", name );
			return 0;
		case IDT3_SND_ERR_DIRECT_PLAYER_SOUND:
			Com_Printf( S_COLOR_YELLOW "WARNING: Tried to load player sound directly: %s\n", name );
			return 0;
		case IDT3_SND_ERR_BANK_FULL:
			Com_Error( ERR_FATAL, "S_FindName: out of sfx_t" );
			return 0;
		default:
			return 0;
		}
	}

	if ( !needs_load ) {
		return handle;
	}

	if ( !LoadSoundIntoSlot( handle, name ) ) {
		Com_Printf( S_COLOR_YELLOW "WARNING: could not find %s - using default\n", name );
		return 0;
	}
	return handle;
}

void S_StartSound( vec3_t origin, int entnum, int entchannel, sfxHandle_t sfx ) {
	int	slot = -1;
	int	err;

	if ( !snd_started || !snd_engine ) {
		return;
	}
	if ( s_show && s_show->integer == 1 ) {
		int		painted = 0;
		char	name[MAX_QPATH] = "";
		idt3_rs_snd_info( snd_engine, NULL, &painted, NULL, NULL );
		if ( idt3_rs_snd_asset_info( snd_engine, sfx, NULL, NULL, name, sizeof( name ) ) ) {
			Com_Printf( "%i : %s\n", painted, name );
		}
	}

	err = idt3_rs_snd_play_spatial( snd_engine, origin, entnum, entchannel, sfx, 0,
		Com_Milliseconds(), &slot );
	if ( err == IDT3_SND_ERR_BAD_ENTITY ) {
		Com_Error( ERR_DROP, "S_StartSound: bad entitynum %i", entnum );
	} else if ( err == IDT3_SND_ERR_HANDLE_RANGE ) {
		Com_Printf( S_COLOR_YELLOW "S_StartSound: handle %i out of range\n", sfx );
	}
}

void S_StartLocalSound( sfxHandle_t sfx, int channelNum ) {
	int	slot = -1;
	int	err;

	if ( !snd_started || !snd_engine ) {
		return;
	}
	err = idt3_rs_snd_play_spatial( snd_engine, NULL, 0, channelNum, sfx, 1,
		Com_Milliseconds(), &slot );
	if ( err == IDT3_SND_ERR_HANDLE_RANGE ) {
		Com_Printf( S_COLOR_YELLOW "S_StartLocalSound: handle %i out of range\n", sfx );
	}
}

void S_ClearSoundBuffer( void ) {
	int	clear;

	if ( !snd_started || !snd_engine ) {
		return;
	}

	idt3_rs_snd_flush( snd_engine );
	Com_Memset( s_rawend, 0, sizeof( s_rawend ) );
	SyncLegacyStreamGlobals();

	clear = ( dma.samplebits == 8 ) ? 0x80 : 0;
	SNDDMA_BeginPainting();
	if ( dma.buffer ) {
		Com_Memset( dma.buffer, clear, dma.samples * ( dma.samplebits / 8 ) );
	}
	SNDDMA_Submit();
}

void S_StopAllSounds( void ) {
	if ( !snd_started ) {
		return;
	}
	S_StopBackgroundTrack();
	S_ClearSoundBuffer();
}

void S_StopLoopingSound( int entityNum ) {
	if ( snd_engine ) {
		idt3_rs_snd_halt_loop( snd_engine, entityNum );
	}
}

void S_ClearLoopingSounds( qboolean killall ) {
	if ( snd_engine ) {
		idt3_rs_snd_prune_loops( snd_engine, killall ? 1 : 0 );
	}
}

void S_AddLoopingSound( int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx ) {
	int	err;

	if ( !snd_started || !snd_engine ) {
		return;
	}
	err = idt3_rs_snd_attach_loop( snd_engine, entityNum, origin, velocity, sfx,
		cls.framecount, ( s_doppler && s_doppler->integer ) ? 1 : 0, 0 );
	if ( err == IDT3_SND_ERR_HANDLE_RANGE ) {
		Com_Printf( S_COLOR_YELLOW "S_AddLoopingSound: handle %i out of range\n", sfx );
	} else if ( err == IDT3_SND_ERR_ZERO_LENGTH_LOOP ) {
		char name[MAX_QPATH] = "";
		idt3_rs_snd_asset_info( snd_engine, sfx, NULL, NULL, name, sizeof( name ) );
		Com_Error( ERR_DROP, "%s has length 0", name );
	}
}

void S_AddRealLoopingSound( int entityNum, const vec3_t origin, const vec3_t velocity, sfxHandle_t sfx ) {
	int	err;

	if ( !snd_started || !snd_engine ) {
		return;
	}
	err = idt3_rs_snd_attach_loop( snd_engine, entityNum, origin, velocity, sfx,
		cls.framecount, 0, 1 );
	if ( err == IDT3_SND_ERR_HANDLE_RANGE ) {
		Com_Printf( S_COLOR_YELLOW "S_AddRealLoopingSound: handle %i out of range\n", sfx );
	} else if ( err == IDT3_SND_ERR_ZERO_LENGTH_LOOP ) {
		char name[MAX_QPATH] = "";
		idt3_rs_snd_asset_info( snd_engine, sfx, NULL, NULL, name, sizeof( name ) );
		Com_Error( ERR_DROP, "%s has length 0", name );
	}
}

void S_UpdateEntityPosition( int entityNum, const vec3_t origin ) {
	int	err;

	if ( !snd_engine ) {
		return;
	}
	err = idt3_rs_snd_move_entity( snd_engine, entityNum, origin );
	if ( err == IDT3_SND_ERR_BAD_ENTITY ) {
		Com_Error( ERR_DROP, "S_UpdateEntityPosition: bad entitynum %i", entityNum );
	}
}

void S_Respatialize( int entityNum, const vec3_t origin, vec3_t axis[3], int inwater ) {
	float	axes9[9];

	(void)inwater;
	if ( !snd_started || !snd_engine ) {
		return;
	}
	axes9[0] = axis[0][0]; axes9[1] = axis[0][1]; axes9[2] = axis[0][2];
	axes9[3] = axis[1][0]; axes9[4] = axis[1][1]; axes9[5] = axis[1][2];
	axes9[6] = axis[2][0]; axes9[7] = axis[2][1]; axes9[8] = axis[2][2];
	idt3_rs_snd_update_listener( snd_engine, entityNum, origin, axes9, Com_Milliseconds() );
}

void S_RawSamples( int stream, int samples, int rate, int width, int channels,
	const byte *data, float volume, int entityNum ) {
	idt3_snd_settings_t	settings;
	size_t				data_len;
	int					overflow;

	if ( !snd_started || !snd_engine || samples <= 0 || width <= 0 || channels <= 0 ) {
		return;
	}
	if ( stream == 0 && s_rawend[0] != s_synced_rawend0 ) {
		/* cl_cin.c wrote s_rawend[0] = s_soundtime to resync RoQ audio. */
		idt3_rs_snd_reset_raw( snd_engine, 0 );
	}
	ReadSettings( &settings );
	data_len = (size_t)samples * (size_t)width * (size_t)channels;
	overflow = idt3_rs_snd_push_raw( snd_engine, stream, samples, rate, width, channels,
		data, data_len, volume, entityNum, &settings );
	if ( stream == 0 ) {
		SyncLegacyStreamGlobals();
	}
	if ( overflow ) {
		Com_DPrintf( "S_RawSamples: stream %i overflowed\n", stream );
	}
}

void S_StartBackgroundTrack( const char *intro, const char *loop ) {
	if ( !intro ) {
		intro = "";
	}
	if ( !loop || !loop[0] ) {
		loop = intro;
	}
	Com_DPrintf( "S_StartBackgroundTrack( %s, %s )\n", intro, loop );

	if ( !*intro ) {
		S_StopBackgroundTrack();
		return;
	}

	Q_strncpyz( bg_loop_name, loop, sizeof( bg_loop_name ) );
	OpenBackgroundStream( intro );
}

void S_StopBackgroundTrack( void ) {
	CloseBackgroundStream();
	if ( snd_engine ) {
		idt3_rs_snd_reset_raw( snd_engine, 0 );
	}
	s_rawend[0] = 0;
	SyncLegacyStreamGlobals();
}

void S_UpdateBackgroundTrack( void ) {
	byte	raw[30000];
	int		reopens = 0;

	if ( !snd_started || !snd_engine || !bg_track.active ) {
		return;
	}
	if ( !s_musicVolume || s_musicVolume->value <= 0.0f ) {
		return;
	}

	for ( ;; ) {
		int	file_samples = idt3_rs_snd_music_pull_frames( snd_engine,
			bg_track.rate, bg_track.width, bg_track.channels, sizeof( raw ) );
		int	frame_bytes = bg_track.width * bg_track.channels;
		int	file_bytes;
		int	r = 0;
		int	got_samples;

		if ( file_samples <= 0 || frame_bytes <= 0 ) {
			return;
		}
		file_bytes = file_samples * frame_bytes;
		if ( file_bytes > (int)sizeof( raw ) ) {
			file_bytes = (int)sizeof( raw );
			file_samples = file_bytes / frame_bytes;
			file_bytes = file_samples * frame_bytes;
		}

		if ( bg_track.is_wav ) {
			int remaining = bg_track.wav_size - bg_track.wav_pos;
			if ( remaining > 0 ) {
				int to_read = file_bytes < remaining ? file_bytes : remaining;
				r = FS_Read( raw, to_read, bg_track.wav_file );
				if ( r > 0 ) {
					bg_track.wav_pos += r;
				}
			}
		} else if ( bg_track.codec_stream ) {
			r = bg_track.codec_stream->codec->read( bg_track.codec_stream, file_bytes, raw );
		}

		/* Less than one frame left counts as the end of the file. */
		got_samples = r / frame_bytes;
		if ( got_samples > 0 ) {
			int	end_before = idt3_rs_snd_raw_end( snd_engine, 0 );

			S_RawSamples( 0, got_samples, bg_track.rate, bg_track.width,
				bg_track.channels, raw, s_musicVolume->value, -1 );
			if ( idt3_rs_snd_raw_end( snd_engine, 0 ) == end_before ) {
				/* The mixer took nothing (24-bit samples, more than two
				 * channels) and never will. The C loop did not return here. */
				Com_Printf( S_COLOR_YELLOW "WARNING: can't play music with %i bits and %i channels\n",
					bg_track.width * 8, bg_track.channels );
				S_StopBackgroundTrack();
				return;
			}
			reopens = 0;
		} else {
			if ( bg_loop_name[0] && reopens == 0 ) {
				reopens++;
				OpenBackgroundStream( bg_loop_name );
				if ( !bg_track.active ) {
					return;
				}
			} else {
				S_StopBackgroundTrack();
				return;
			}
		}
	}
}

void S_Update( void ) {
	idt3_snd_settings_t	settings;
	idt3_snd_report_t	report;
	float				avi_fps = 0.0f;
	int					dma_pos = 0;
	size_t				ring_bytes;

	if ( s_muted && s_muteWhenMinimized && s_muteWhenUnfocused ) {
		if ( s_muted->integer ) {
			if ( !( s_muteWhenMinimized->integer && com_minimized->integer ) &&
				 !( s_muteWhenUnfocused->integer && com_unfocused->integer ) ) {
				s_muted->integer = qfalse;
				s_muted->modified = qtrue;
			}
		} else {
			if ( ( s_muteWhenMinimized->integer && com_minimized->integer ) ||
				 ( s_muteWhenUnfocused->integer && com_unfocused->integer ) ) {
				s_muted->integer = qtrue;
				s_muted->modified = qtrue;
			}
		}
	}

	if ( !snd_started || !snd_engine ) {
		return;
	}

	if ( s_show && s_show->integer == 2 ) {
		int	i;
		int	total = 0;
		int	painted = 0;
		for ( i = 0; i < MAX_CHANNELS; i++ ) {
			int left = 0, right = 0, handle = 0;
			if ( idt3_rs_snd_active_voice( snd_engine, i, &left, &right, &handle ) && ( left || right ) ) {
				char name[MAX_QPATH] = "";
				idt3_rs_snd_asset_info( snd_engine, handle, NULL, NULL, name, sizeof( name ) );
				Com_Printf( "%d %d %s\n", left, right, name );
				total++;
			}
		}
		idt3_rs_snd_info( snd_engine, NULL, &painted, NULL, NULL );
		Com_Printf( "----(%i)---- painted: %i\n", total, painted );
	}

	S_UpdateBackgroundTrack();

	ReadSettings( &settings );
	if ( CL_VideoRecording() && cl_aviFrameRate ) {
		avi_fps = cl_aviFrameRate->value;
	} else {
		dma_pos = SNDDMA_GetDMAPos();
	}

	ring_bytes = (size_t)dma.samples * (size_t)( dma.samplebits / 8 );
	Com_Memset( &report, 0, sizeof( report ) );
	{
		int want_tap = ( snd_tap_enabled || ( s_show && s_show->integer == 3 ) ) ? 1 : 0;

		SNDDMA_BeginPainting();
		idt3_rs_snd_step_dma( snd_engine, Com_Milliseconds(), dma_pos, avi_fps, 0, &settings,
			dma.buffer, ring_bytes, want_tap, &report );
		SNDDMA_Submit();
		SyncLegacyStreamGlobals();

		if ( s_show && s_show->integer == 3 ) {
			size_t					count = 0;
			size_t					k;
			const idt3_snd_tap_t	*tap = idt3_rs_snd_tap_entries( snd_engine, &count );
			for ( k = 0; k < count; k++ ) {
				Com_Printf( "tap[%u] kind=%d slot=%u sfx=%u gain=(%d,%d) pos=%d len=%d doppler=%.3f\n",
					(unsigned)k, tap[k].kind, tap[k].slot, tap[k].sound_id,
					tap[k].left_gain, tap[k].right_gain, tap[k].sample_pos,
					tap[k].sample_count, tap[k].doppler_scale );
			}
		}
	}

	if ( report.wrapped_reset ) {
		S_StopBackgroundTrack();
	}

	if ( avi_fps > 0.0f ) {
		size_t		avi_len = 0;
		const byte	*avi_pcm = idt3_rs_snd_avi_pcm( snd_engine, &avi_len );
		if ( avi_pcm && avi_len > 0 ) {
			CL_WriteAVIAudioFrame( avi_pcm, (int)avi_len );
		}
	}
}

#ifdef USE_VOIP
void S_StartCapture( void ) {
	SNDDMA_StartCapture();
}

int S_AvailableCaptureSamples( void ) {
	return SNDDMA_AvailableCaptureSamples();
}

void S_Capture( int samples, byte *data ) {
	SNDDMA_Capture( samples, data );
}

void S_StopCapture( void ) {
	SNDDMA_StopCapture();
}

void S_MasterGain( float gain ) {
	SNDDMA_MasterGain( gain );
}
#endif

static void S_Play_f( void ) {
	int	i;
	int	c = Cmd_Argc();

	if ( !snd_started ) {
		return;
	}
	if ( c < 2 ) {
		Com_Printf( "Usage: play <sound filename> [sound filename] [sound filename] ...\n" );
		return;
	}
	for ( i = 1; i < c; i++ ) {
		sfxHandle_t h = S_RegisterSound( Cmd_Argv( i ), qfalse );
		if ( h ) {
			S_StartLocalSound( h, CHAN_LOCAL_SOUND );
		}
	}
}

static void S_Music_f( void ) {
	int	c = Cmd_Argc();

	if ( c == 2 ) {
		S_StartBackgroundTrack( Cmd_Argv( 1 ), NULL );
	} else if ( c == 3 ) {
		S_StartBackgroundTrack( Cmd_Argv( 1 ), Cmd_Argv( 2 ) );
	} else {
		Com_Printf( "Usage: music <musicfile> [loopfile]\n" );
	}
}

static void S_StopMusic_f( void ) {
	S_StopBackgroundTrack();
}

void S_Init( void ) {
	cvar_t			*cv;
	idt3_snd_spec_t	spec;

	Com_Printf( "------ Initializing Sound ------\n" );

	s_volume = Cvar_Get( "s_volume", "0.8", CVAR_ARCHIVE );
	s_musicVolume = Cvar_Get( "s_musicvolume", "0.25", CVAR_ARCHIVE );
	s_muted = Cvar_Get( "s_muted", "0", CVAR_ROM );
	s_doppler = Cvar_Get( "s_doppler", "1", CVAR_ARCHIVE );
	s_backend = Cvar_Get( "s_backend", "", CVAR_ROM );
	s_muteWhenMinimized = Cvar_Get( "s_muteWhenMinimized", "0", CVAR_ARCHIVE );
	s_muteWhenUnfocused = Cvar_Get( "s_muteWhenUnfocused", "0", CVAR_ARCHIVE );
	s_mixahead = Cvar_Get( "s_mixahead", "0.2", CVAR_ARCHIVE );
	s_mixPreStep = Cvar_Get( "s_mixPreStep", "0.05", CVAR_ARCHIVE );
	s_show = Cvar_Get( "s_show", "0", CVAR_CHEAT );
	s_testsound = Cvar_Get( "s_testsound", "0", CVAR_CHEAT );

	cv = Cvar_Get( "s_initsound", "1", 0 );
	if ( !cv->integer ) {
		Com_Printf( "Sound disabled.\n" );
	} else {
		Cmd_AddCommand( "play", S_Play_f );
		Cmd_AddCommand( "music", S_Music_f );
		Cmd_AddCommand( "stopmusic", S_StopMusic_f );
		Cmd_AddCommand( "s_list", S_SoundList );
		Cmd_AddCommand( "s_stop", S_StopAllSounds );
		Cmd_AddCommand( "s_info", S_SoundInfo );

		if ( SNDDMA_Init() ) {
			spec.sample_rate = dma.speed;
			spec.channels = dma.channels;
			spec.sample_bits = dma.samplebits;
			spec.is_float = dma.isfloat;
			spec.ring_frames = dma.fullsamples;
			spec.submission_chunk = dma.submission_chunk;

			if ( snd_engine ) {
				idt3_rs_snd_free( snd_engine );
			}
			snd_engine = idt3_rs_snd_new( &spec );
			snd_started = ( snd_engine != NULL ) ? qtrue : qfalse;

			Cvar_Set( "s_backend", "rust" );
			S_StopAllSounds();
			S_SoundInfo();
			Com_Printf( "Sound initialization successful.\n" );
		} else {
			Com_Printf( "Sound initialization failed.\n" );
		}
	}

	Com_Printf( "--------------------------------\n" );
}

void S_Shutdown( void ) {
	if ( snd_started ) {
		S_StopBackgroundTrack();
		SNDDMA_Shutdown();
		if ( snd_engine ) {
			idt3_rs_snd_free( snd_engine );
			snd_engine = NULL;
		}
		snd_started = qfalse;
	}

	Cmd_RemoveCommand( "play" );
	Cmd_RemoveCommand( "music" );
	Cmd_RemoveCommand( "stopmusic" );
	Cmd_RemoveCommand( "s_list" );
	Cmd_RemoveCommand( "s_stop" );
	Cmd_RemoveCommand( "s_info" );
}
