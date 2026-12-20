/* Sound oracle test driver: exercises registration, spatialization, voice
 * allocation/eviction, looping/merging/Doppler, raw streams, background music,
 * output formats (Stereo16, Float32, Mono16, Stereo8), AVI audio capture, and
 * real OpenArena WAV assets. Prints canonical below-API tap records and mixed
 * PCM hashes so C and Rust builds can be compared line-by-line. */
#include "host.h"

#define TRY_ERR( expr ) \
	do { \
		hostErrorText[0] = '\0'; \
		if ( setjmp( hostError ) == 0 ) { \
			expr; \
		} \
	} while ( 0 )

static void IdentityAxes( vec3_t axes[3] ) {
	VectorSet( axes[0], 1.0f, 0.0f, 0.0f );
	VectorSet( axes[1], 0.0f, 1.0f, 0.0f );
	VectorSet( axes[2], 0.0f, 0.0f, 1.0f );
}

static void Rotated90Axes( vec3_t axes[3] ) {
	/* Facing +Y: forward=(0,1,0), left=(-1,0,0), up=(0,0,1). */
	VectorSet( axes[0], 0.0f, 1.0f, 0.0f );
	VectorSet( axes[1], -1.0f, 0.0f, 0.0f );
	VectorSet( axes[2], 0.0f, 0.0f, 1.0f );
}

static void DumpMix( const char *sec, const char *tag ) {
	oracle_tap_t taps[512];
	int ntaps = Oracle_TapCollect( taps, 512 );
	size_t bytes = (size_t)dma.samples * (size_t)( dma.samplebits / 8 );
	uint64_t hash = dma.buffer ? Host_FNV1a( dma.buffer, bytes ) : 0;
	int nonzero = 0;
	int peak = 0;
	int i;

	if ( dma.buffer ) {
		if ( dma.isfloat && dma.samplebits == 32 ) {
			const float *fp = (const float *)dma.buffer;
			for ( i = 0; i < dma.samples; i++ ) {
				float v = fp[i];
				if ( v != 0.0f ) {
					int mag = (int)( ( v < 0.0f ? -v : v ) * 32767.0f + 0.5f );
					nonzero++;
					if ( mag > peak ) peak = mag;
				}
			}
		} else if ( dma.samplebits == 16 ) {
			const int16_t *sp = (const int16_t *)dma.buffer;
			for ( i = 0; i < dma.samples; i++ ) {
				int v = sp[i];
				if ( v != 0 ) {
					int mag = v < 0 ? -v : v;
					nonzero++;
					if ( mag > peak ) peak = mag;
				}
			}
		} else if ( dma.samplebits == 8 ) {
			for ( i = 0; i < dma.samples; i++ ) {
				int v = (int)dma.buffer[i] - 128;
				if ( v != 0 ) {
					int mag = v < 0 ? -v : v;
					nonzero++;
					if ( mag > peak ) peak = mag;
				}
			}
		}
	}

	printf( "%s %s: taps=%d nz=%d peak=%d pcm=%016llx\n",
		sec, tag, ntaps, nonzero, peak, (unsigned long long)hash );
	for ( i = 0; i < ntaps && i < 24; i++ ) {
		printf( "%s %s tap[%d]: k=%d slot=%u sfx=%u ent=%d ch=%d g=(%d,%d) pos=%d len=%d dop=%.4f\n",
			sec, tag, i, taps[i].kind, taps[i].slot, taps[i].sound_id,
			taps[i].entity, taps[i].ent_channel, taps[i].left_gain, taps[i].right_gain,
			taps[i].sample_pos, taps[i].sample_count, taps[i].doppler_scale );
	}
}

static void StepUpdate( int ms, int dma_frame_pos ) {
	Oracle_TapClear();
	Host_SetTime( ms );
	Host_SetDMAPos( dma_frame_pos * dma.channels );
	S_Update();
}

static void RunRegister( void ) {
	const char *sec = "register";
	vec3_t axes[3], zero = { 0, 0, 0 };
	sfxHandle_t h0, h1, h1_ci, h_noext, h_extfmt, h_miss;
	sfxHandle_t h_short, h_bits, h_nodata, h_neg;
	sfxHandle_t h_empty, h_star, h_long;
	char longName[80];

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h0 = S_RegisterSound( "sound/feedback/hit.wav", qfalse );
	h1 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	h1_ci = S_RegisterSound( "SOUND/TEST_MONO16_22K.WAV", qfalse );
	h_noext = S_RegisterSound( "sound/test_mono16_22k", qfalse );
	h_extfmt = S_RegisterSound( "sound/test_extfmt_junk.wav", qfalse );
	h_miss = S_RegisterSound( "sound/does_not_exist.wav", qfalse );
	h_short = S_RegisterSound( "sound/bad_short.wav", qfalse );
	h_bits = S_RegisterSound( "sound/bad_bits.wav", qfalse );
	h_nodata = S_RegisterSound( "sound/bad_nodata.wav", qfalse );
	h_neg = S_RegisterSound( "sound/bad_negchunk.wav", qfalse );
	h_empty = S_RegisterSound( "", qfalse );
	h_star = S_RegisterSound( "*death1.wav", qfalse );
	memset( longName, 'a', 64 );
	longName[64] = '\0';
	h_long = S_RegisterSound( longName, qfalse );

	printf( "%s handles: %d %d %d %d %d miss=%d bad=(%d,%d,%d,%d) inv=(%d,%d,%d)\n",
		sec, h0, h1, h1_ci, h_noext, h_extfmt, h_miss,
		h_short, h_bits, h_nodata, h_neg, h_empty, h_star, h_long );

	TRY_ERR( S_RegisterSound( NULL, qfalse ) );
	printf( "%s null_err: %s\n", sec, hostErrorText );

	/* DisableSounds must silence and ignore starts until BeginRegistration. */
	S_DisableSounds();
	S_StartLocalSound( h1, CHAN_LOCAL_SOUND );
	StepUpdate( 200, 0 );
	DumpMix( sec, "disabled" );

	S_BeginRegistration();
	S_Respatialize( 0, zero, axes, 0 );
	S_StartLocalSound( h_extfmt, CHAN_LOCAL_SOUND );
	StepUpdate( 250, 256 );
	DumpMix( sec, "reenabled" );

	S_Shutdown();
}

static void RunSpatial( void ) {
	const char *sec = "spatial";
	vec3_t axes[3], rot[3], zero = { 0, 0, 0 };
	vec3_t p_right = { 0, -60, 0 };
	vec3_t p_left = { 0, 60, 0 };
	vec3_t p_front = { 60, 0, 0 };
	vec3_t p_mid = { 400, -100, 0 };
	vec3_t p_far = { 2000, 0, 0 };
	vec3_t p_near_self = { 30, 0, 0 };
	vec3_t p_third_self = { 0, -60, 0 };
	sfxHandle_t h22, h8, h44, hst;

	IdentityAxes( axes );
	Rotated90Axes( rot );
	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	h8 = S_RegisterSound( "sound/test_mono8_11k.wav", qfalse );
	h44 = S_RegisterSound( "sound/test_mono16_44k.wav", qfalse );
	hst = S_RegisterSound( "sound/test_stereo16_22k.wav", qfalse );

	/* 1. Pan right (inside 80 full-vol radius). */
	S_Respatialize( 0, zero, axes, 0 );
	Host_SetTime( 150 );
	S_StartSound( p_right, 2, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 160, 0 );
	DumpMix( sec, "pan_right" );

	/* 2. Pan left with 8-bit 11kHz upsampled WAV. */
	S_ClearSoundBuffer();
	Host_SetTime( 220 );
	S_StartSound( p_left, 3, 0, h8 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 240, 512 );
	DumpMix( sec, "pan_left_8bit11k" );

	/* 3. Mid-range distance attenuation + 44kHz downsampled WAV + rotated listener. */
	S_ClearSoundBuffer();
	Host_SetTime( 300 );
	S_StartSound( p_mid, 4, 0, h44 );
	S_Respatialize( 0, zero, rot, 0 );
	StepUpdate( 320, 1024 );
	DumpMix( sec, "atten_rot_44k" );

	/* 4. Beyond audible range -> silent. */
	S_ClearSoundBuffer();
	Host_SetTime( 380 );
	S_StartSound( p_far, 5, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 400, 1536 );
	DumpMix( sec, "beyond_range" );

	/* 5. Stereo WAV ahead + dynamic entity position update mid-sound. */
	S_ClearSoundBuffer();
	S_UpdateEntityPosition( 7, p_right );
	Host_SetTime( 460 );
	S_StartSound( NULL, 7, 0, hst );
	S_StartSound( p_front, 8, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 480, 2048 );
	DumpMix( sec, "stereo_ent_before_move" );

	S_UpdateEntityPosition( 7, p_left );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 510, 2304 );
	DumpMix( sec, "stereo_ent_after_move" );

	/* 6. First-person (dist 30 <= 48 -> full volume) vs third-person (dist 60 > 48 -> panned). */
	S_ClearSoundBuffer();
	S_Respatialize( 1, zero, axes, 0 );
	Host_SetTime( 600 );
	S_StartSound( p_near_self, 1, 0, h22 );
	S_Respatialize( 1, zero, axes, 0 );
	StepUpdate( 620, 2560 );
	DumpMix( sec, "first_person" );

	S_ClearSoundBuffer();
	Host_SetTime( 700 );
	S_StartSound( p_third_self, 1, 0, h22 );
	S_Respatialize( 1, zero, axes, 0 );
	StepUpdate( 720, 3072 );
	DumpMix( sec, "third_person" );

	/* 7. Local sound + error checks. */
	S_ClearSoundBuffer();
	Host_SetTime( 800 );
	S_StartLocalSound( h22, CHAN_LOCAL_SOUND );
	StepUpdate( 820, 3584 );
	DumpMix( sec, "local" );

	TRY_ERR( S_StartSound( NULL, -1, 0, h22 ) );
	printf( "%s bad_ent_start: %s\n", sec, hostErrorText );
	TRY_ERR( S_UpdateEntityPosition( 2000, zero ) );
	printf( "%s bad_ent_pos: %s\n", sec, hostErrorText );

	S_Shutdown();
}

static void RunVoices( void ) {
	const char *sec = "voices";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t pos = { 40, 0, 0 };
	sfxHandle_t h22;
	int k;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	S_Respatialize( 0, zero, axes, 0 );

	/* 1. 50ms duplicate suppression + non-listener cap (allowed=4 -> max 5). */
	Host_SetTime( 100 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 130 ); S_StartSound( pos, 3, 0, h22 ); /* dropped (<50ms) */
	Host_SetTime( 150 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 210 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 270 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 330 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 390 ); S_StartSound( pos, 3, 0, h22 ); /* dropped (inplay=5 > 4) */
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 400, 0 );
	DumpMix( sec, "dedup_and_cap" );

	/* 2. Saturate all 96 channels: 1 announcer at t=500 + 95 normal voices -> 97th evicts oldest normal. */
	S_ClearSoundBuffer();
	Host_SetTime( 500 );
	S_StartSound( pos, 2, CHAN_ANNOUNCER, h22 );
	for ( k = 0; k < 95; k++ ) {
		Host_SetTime( 600 + k * 60 );
		S_StartSound( pos, 10 + ( k % 40 ), 0, h22 );
	}
	Host_SetTime( 20000 );
	S_StartSound( pos, 99, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 20020, 512 );
	DumpMix( sec, "eviction_96" );

	/* 3. Advance past 2048-frame clip length so all voices finish and free cleanly. */
	StepUpdate( 20200, 3200 );
	DumpMix( sec, "after_finish" );

	/* 4. StopAllSounds clears active voices. */
	Host_SetTime( 20300 );
	S_StartSound( pos, 5, 0, h22 );
	S_StopAllSounds();
	StepUpdate( 20350, 3712 );
	DumpMix( sec, "after_stop_all" );

	/* 5. Duplicate suppression alone, far below the voice cap that hides it in step 1. */
	S_ClearSoundBuffer();
	Host_SetTime( 20400 ); S_StartSound( pos, 3, 0, h22 );
	Host_SetTime( 20449 ); S_StartSound( pos, 3, 0, h22 ); /* dropped (49ms) */
	Host_SetTime( 20450 ); S_StartSound( pos, 3, 0, h22 ); /* 50ms: plays */
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 20460, 4224 );
	DumpMix( sec, "dedup_only" );

	S_Shutdown();
}

static void RunLoops( void ) {
	const char *sec = "loops";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p1 = { 40, -30, 0 };
	vec3_t p2 = { 40, 30, 0 };
	vec3_t p3 = { 50, 0, 0 };
	vec3_t p_dop = { 100, 0, 0 };
	vec3_t v_fast = { 1500, 0, 0 };
	sfxHandle_t hloop, hloop2, hodd, hst, h22, hzero;
	int i;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	hloop = S_RegisterSound( "sound/test_loop_1024.wav", qfalse );
	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	hzero = S_RegisterSound( "sound/test_zero.wav", qfalse );
	hloop2 = S_RegisterSound( "sound/test_loop_2048.wav", qfalse );
	hodd = S_RegisterSound( "sound/test_loop_1500.wav", qfalse );
	hst = S_RegisterSound( "sound/test_stereo16_22k.wav", qfalse );

	/* 1. Merge 3 identical loops (two 3D vol=127 + one ambient vol=90 -> clamped at 255). */
	Host_SetFrameCount( 10 );
	S_UpdateEntityPosition( 0, zero );
	S_AddLoopingSound( 5, p1, zero, hloop );
	S_AddLoopingSound( 6, p2, zero, hloop );
	S_AddRealLoopingSound( 7, p3, zero, hloop );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 150, 0 );
	DumpMix( sec, "merged_loops" );

	/* 2. ClearLoopingSounds(false) drops 3D loops (5,6) and keeps ambient loop (7). */
	S_ClearLoopingSounds( qfalse );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 200, 512 );
	DumpMix( sec, "after_clear_nonkill" );

	/* 3. StopLoopingSound(7) stops ambient loop while preserving entity 7's origin! */
	S_StopLoopingSound( 7 );
	S_StartSound( NULL, 7, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 250, 1024 );
	DumpMix( sec, "after_stop_loop_keeps_pos" );

	/* 4. ClearLoopingSounds(true) clears everything. */
	S_ClearSoundBuffer();
	S_AddRealLoopingSound( 8, p1, zero, hloop );
	S_ClearLoopingSounds( qtrue );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 300, 1536 );
	DumpMix( sec, "after_clear_killall" );

	/* 5. Doppler active (s_doppler=1) vs disabled (s_doppler=0). */
	S_ClearSoundBuffer();
	Host_SetFrameCount( 20 );
	S_UpdateEntityPosition( 0, zero );
	S_AddLoopingSound( 9, p_dop, v_fast, hloop );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 360, 2048 );
	DumpMix( sec, "doppler_on" );

	Cvar_Set( "s_doppler", "0" );
	S_ClearSoundBuffer();
	Host_SetFrameCount( 21 );
	S_UpdateEntityPosition( 0, zero );
	S_AddLoopingSound( 9, p_dop, v_fast, hloop );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 420, 2560 );
	DumpMix( sec, "doppler_off" );

	/* Doppler over several chunks of the C sample storage, over a padded last
	 * chunk, in stereo, and on top of another voice. */
	Cvar_Set( "s_doppler", "1" );
	for ( i = 0; i < 6; i++ ) {
		static const char *const tags[] = {
			"doppler_two_chunks", "doppler_padded", "doppler_stereo",
			"doppler_slow", "doppler_stereo_slow", "doppler_over_voice"
		};
		const sfxHandle_t loops[] = { hloop2, hodd, hst, hodd, hst, hloop2 };
		vec3_t v_slow = { 1013, 0, 0 };
		S_ClearSoundBuffer();
		Host_SetFrameCount( 22 + i );
		S_UpdateEntityPosition( 0, zero );
		S_AddLoopingSound( 9, p_dop, i == 3 || i == 4 ? v_slow : v_fast, loops[i] );
		if ( i == 5 ) {
			S_StartLocalSound( h22, CHAN_LOCAL_SOUND );
		}
		S_Respatialize( 0, zero, axes, 0 );
		StepUpdate( 480 + i * 60, 3072 + i * 512 );
		DumpMix( sec, tags[i] );
	}

	/* 6. Zero-length loop raises Com_Error(ERR_DROP). */
	TRY_ERR( S_AddLoopingSound( 10, p1, zero, hzero ) );
	printf( "%s zero_loop_err: %s\n", sec, hostErrorText );

	S_Shutdown();
}

static void RunStreams( void ) {
	const char *sec = "streams";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_right = { 0, -60, 0 };
	int16_t raw16_st[1024];
	int16_t raw16_mo[512];
	byte raw8_st[1024];
	byte raw8_mo[512];
	int i;

	IdentityAxes( axes );
	for ( i = 0; i < 512; i++ ) {
		raw16_st[i * 2] = (int16_t)( ( ( i * 197 ) % 16000 ) - 8000 );
		raw16_st[i * 2 + 1] = (int16_t)( ( ( i * 313 ) % 16000 ) - 8000 );
		raw16_mo[i] = (int16_t)( ( ( i * 251 ) % 14000 ) - 7000 );
		raw8_st[i * 2] = (byte)( (i * 5) & 0x7f );
		raw8_st[i * 2 + 1] = (byte)( -( (i * 3) & 0x7f ) );
		raw8_mo[i] = (byte)( 128 + ( (i * 7) % 80 ) - 40 );
	}

	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();
	S_Respatialize( 0, zero, axes, 0 );

	/* 1. Stereo 16-bit 22050 raw stream + spatialized VoIP mono 16-bit stream 3. */
	S_UpdateEntityPosition( 5, p_right );
	S_RawSamples( 0, 512, 22050, 2, 2, (const byte *)raw16_st, 0.75f, -1 );
	S_RawSamples( 3, 512, 11025, 2, 1, (const byte *)raw16_mo, 0.9f, 5 );
	StepUpdate( 140, 0 );
	DumpMix( sec, "raw16_and_voip" );

	/* 2. 8-bit stereo (signed) + 8-bit mono (unsigned) + scaled stereo16. */
	S_ClearSoundBuffer();
	S_RawSamples( 1, 512, 22050, 1, 2, raw8_st, 0.8f, -1 );
	S_RawSamples( 2, 512, 22050, 1, 1, raw8_mo, 0.8f, -1 );
	S_RawSamples( 4, 512, 44100, 2, 2, (const byte *)raw16_st, 0.6f, -1 );
	StepUpdate( 180, 512 );
	DumpMix( sec, "raw8_and_scaled" );

	/* 3. Background music track: intro -> loop transition -> stop. */
	S_ClearSoundBuffer();
	S_StartBackgroundTrack( "music/intro.wav", "music/loop.wav" );
	StepUpdate( 220, 1024 );
	DumpMix( sec, "music_intro" );
	StepUpdate( 280, 7500 );
	DumpMix( sec, "music_looped" );
	S_StopBackgroundTrack();
	StepUpdate( 340, 8000 );
	DumpMix( sec, "music_stopped" );

	/* 4. s_muted, s_volume, s_testsound. */
	S_ClearSoundBuffer();
	S_RawSamples( 0, 512, 22050, 2, 2, (const byte *)raw16_st, 1.0f, -1 );
	Cvar_Set( "s_muted", "1" );
	StepUpdate( 400, 1024 );
	DumpMix( sec, "muted" );

	Cvar_Set( "s_muted", "0" );
	Cvar_Set( "s_volume", "0.35" );
	S_ClearSoundBuffer();
	S_StartLocalSound( 0, CHAN_LOCAL_SOUND );
	StepUpdate( 460, 1536 );
	DumpMix( sec, "vol_035" );

	Cvar_Set( "s_volume", "0.8" );
	Cvar_Set( "s_testsound", "1" );
	S_ClearSoundBuffer();
	StepUpdate( 520, 2048 );
	DumpMix( sec, "testsound" );

	/* 5. A minimized window mutes. Setting s_muted alone does not: S_Update
	 * clears it again unless a reason to mute holds (the "muted" step above). */
	Cvar_Set( "s_testsound", "0" );
	Cvar_Set( "s_muteWhenMinimized", "1" );
	Cvar_Set( "com_minimized", "1" );
	S_ClearSoundBuffer();
	S_StartLocalSound( 0, CHAN_LOCAL_SOUND );
	StepUpdate( 580, 2560 );
	DumpMix( sec, "minimized_voice" );
	S_RawSamples( 0, 512, 22050, 2, 2, (const byte *)raw16_st, 1.0f, -1 );
	StepUpdate( 600, 2688 );
	DumpMix( sec, "minimized_raw" );
	Cvar_Set( "com_minimized", "0" );
	S_ClearSoundBuffer();
	S_StartLocalSound( 0, CHAN_LOCAL_SOUND );
	StepUpdate( 660, 3072 );
	DumpMix( sec, "restored" );

	S_Shutdown();
}

/* Music that adds nothing to the stream. C never returns from
 * S_UpdateBackgroundTrack here, so check.py runs this on Rust only: every
 * update has to return, silent, and other sounds have to go on playing. */
static void RunUnplayableMusic( void ) {
	const char *sec = "unplayable_music";
	static const char *const tracks[] = { "music/bits24.wav", "music/subframe.wav", "music/empty.wav" };
	vec3_t axes[3], zero = { 0, 0, 0 };
	int i;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();
	S_Respatialize( 0, zero, axes, 0 );

	for ( i = 0; i < 3; i++ ) {
		S_ClearSoundBuffer();
		S_StartBackgroundTrack( tracks[i], tracks[i] );
		StepUpdate( 200 + i * 200, 512 + i * 1024 );
		DumpMix( sec, "track" );
		S_StartLocalSound( 0, CHAN_LOCAL_SOUND );
		StepUpdate( 300 + i * 200, 1024 + i * 1024 );
		DumpMix( sec, "sound" );
	}
	S_Shutdown();
}

static void RunFormatF32( void ) {
	const char *sec = "fmt_f32";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_right = { 0, -50, 0 };
	sfxHandle_t h22, h8, h44, hloop;

	IdentityAxes( axes );
	/* Exact Emscripten SDL2 WebAudio output configuration! */
	Host_ConfigureDMA( 44100, 2, 32, 1, 5120, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	h8 = S_RegisterSound( "sound/test_mono8_11k.wav", qfalse );
	h44 = S_RegisterSound( "sound/test_mono16_44k.wav", qfalse );
	hloop = S_RegisterSound( "sound/test_loop_1024.wav", qfalse );

	S_StartSound( p_right, 2, 0, h22 );
	S_StartLocalSound( h8, CHAN_LOCAL_SOUND );
	S_StartSound( zero, 3, 0, h44 );
	S_AddRealLoopingSound( 4, p_right, zero, hloop );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 150, 0 );
	DumpMix( sec, "mix_44100_f32" );

	StepUpdate( 200, 1024 );
	DumpMix( sec, "mix_44100_f32_step2" );

	S_Shutdown();
}

static void RunFormatMono16( void ) {
	const char *sec = "fmt_mono16";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_right = { 0, -60, 0 };
	sfxHandle_t h22;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 1, 16, 0, 4096, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	S_StartSound( p_right, 2, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 150, 0 );
	DumpMix( sec, "mono16_right" );

	S_Shutdown();
}

static void RunFormatU8( void ) {
	const char *sec = "fmt_u8";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_left = { 0, 60, 0 };
	sfxHandle_t h22;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 8, 0, 4096, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	h22 = S_RegisterSound( "sound/test_mono16_22k.wav", qfalse );
	S_StartSound( p_left, 2, 0, h22 );
	S_Respatialize( 0, zero, axes, 0 );
	StepUpdate( 150, 0 );
	DumpMix( sec, "stereo8_left" );

	S_Shutdown();
}

static void RunFormatWrapAvi( void ) {
	const char *sec = "fmt_wrap_avi";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_front = { 50, 0, 0 };
	sfxHandle_t hloop;
	size_t aviBytes = 0;
	uint64_t aviHash;
	int step;

	IdentityAxes( axes );
	Host_ConfigureDMA( 22050, 2, 16, 0, 2048, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();

	hloop = S_RegisterSound( "sound/test_loop_1024.wav", qfalse );
	S_AddRealLoopingSound( 5, p_front, zero, hloop );
	S_Respatialize( 0, zero, axes, 0 );

	/* Wrap ring buffer around multiple times. */
	StepUpdate( 120, 1500 );
	DumpMix( sec, "wrap_before" );
	StepUpdate( 160, 200 );
	DumpMix( sec, "wrap_after" );

	/* AVI recording at 25 fps (22050 / 25 = 882 frames/tick). */
	Host_ResetAviCapture();
	Host_SetAviRecording( qtrue, 25 );
	for ( step = 0; step < 4; step++ ) {
		Oracle_TapClear();
		Host_SetTime( 200 + step * 40 );
		S_Update();
	}
	aviHash = Host_AviHash( &aviBytes );
	printf( "%s avi: bytes=%zu hash=%016llx\n", sec, aviBytes, (unsigned long long)aviHash );
	DumpMix( sec, "avi_final" );

	Host_SetAviRecording( qfalse, 25 );
	S_Shutdown();
}

static void RunRealWavs( int argc, char **argv, int first_wav ) {
	const char *sec = "fmt_real";
	vec3_t axes[3], zero = { 0, 0, 0 };
	vec3_t p_off = { 40, -25, 0 };
	int i;
	int loaded = 0;

	IdentityAxes( axes );
	Host_ConfigureDMA( 44100, 2, 16, 0, 8192, 1 );
	Host_SetTime( 100 );
	S_Init();
	Oracle_TapEnable( qtrue );
	S_BeginRegistration();
	S_Respatialize( 0, zero, axes, 0 );

	for ( i = first_wav; i < argc; i++ ) {
		const char *rel = argv[i];
		sfxHandle_t h = S_RegisterSound( rel, qfalse );
		if ( h > 0 || !Q_stricmp( rel, "sound/feedback/hit.wav" ) ) {
			loaded++;
			S_ClearSoundBuffer();
			Host_SetTime( 200 + loaded * 100 );
			S_StartSound( p_off, 2 + ( loaded % 20 ), 0, h );
			S_Respatialize( 0, zero, axes, 0 );
			StepUpdate( 220 + loaded * 100, ( loaded * 256 ) % 4096 );
			if ( loaded <= 8 || loaded == argc - first_wav ) {
				char tag[64];
				Com_sprintf( tag, sizeof( tag ), "wav_%d", loaded );
				DumpMix( sec, tag );
			}
		}
	}
	/* Also hash final combined state across all real WAVs. */
	printf( "%s total: %d of %d real wavs mixed\n", sec, loaded, argc - first_wav );
	S_Shutdown();
}

int main( int argc, char **argv ) {
	const char *corpus_dir;
	const char *real_dir;
	const char *section;

	if ( argc < 5 ) {
		fprintf( stderr, "usage: driver <fault> <corpus_dir> <real_dir> <section> [real_wavs...]\n" );
		return 2;
	}

	hostFault = atoi( argv[1] );
	corpus_dir = argv[2];
	real_dir = argv[3];
	section = argv[4];

	Host_Init();
	Host_SetRoots( corpus_dir, real_dir );

	if ( !strcmp( section, "register" ) ) RunRegister();
	else if ( !strcmp( section, "spatial" ) ) RunSpatial();
	else if ( !strcmp( section, "voices" ) ) RunVoices();
	else if ( !strcmp( section, "loops" ) ) RunLoops();
	else if ( !strcmp( section, "streams" ) ) RunStreams();
	else if ( !strcmp( section, "unplayable_music" ) ) RunUnplayableMusic();
	else if ( !strcmp( section, "fmt_f32" ) ) RunFormatF32();
	else if ( !strcmp( section, "fmt_mono16" ) ) RunFormatMono16();
	else if ( !strcmp( section, "fmt_u8" ) ) RunFormatU8();
	else if ( !strcmp( section, "fmt_wrap_avi" ) ) RunFormatWrapAvi();
	else if ( !strcmp( section, "fmt_real" ) ) RunRealWavs( argc, argv, 5 );
	else {
		fprintf( stderr, "unknown section: %s\n", section );
		return 2;
	}

	return 0;
}
