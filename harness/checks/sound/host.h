#ifndef SOUND_CHECK_HOST_H
#define SOUND_CHECK_HOST_H

#include <setjmp.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"
#include "client/client.h"
#include "client/snd_local.h"
#include "client/snd_public.h"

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
} check_tap_t;

extern int			hostFault;
extern jmp_buf		hostError;
extern char			hostErrorText[1024];

void		Host_Init( void );
void		Host_SetRoots( const char *corpus_dir, const char *real_dir );
void		Host_SetTime( int ms );
void		Host_AdvanceTime( int delta );
void		Host_SetFrameCount( int frame );
void		Host_ConfigureDMA( int rate, int channels, int bits, int isfloat,
				int ring_frames, int submission_chunk );
void		Host_SetDMAPos( int sample_pos );
void		Host_SetAviRecording( qboolean active, int fps );
void		Host_ResetAviCapture( void );
uint64_t	Host_AviHash( size_t *bytes_out );
uint64_t	Host_FNV1a( const byte *data, size_t len );

/* Unified below-API tap interface implemented per build (C tap, Rust tap, stub). */
void		Check_TapClear( void );
void		Check_TapEnable( qboolean enable );
int			Check_TapCollect( check_tap_t *out, int max_out );
void		Check_ResetStaticClock( void );

#endif
