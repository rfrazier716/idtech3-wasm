/* Below-API tap adapter for the Rust sound mixer (reads idt3_rs_snd_tap_entries). */
#include "host.h"
#include "client/snd_rust.h"

extern idt3_snd_engine_t *S_Rust_GetEngine( void );
extern void S_Rust_SetTapEnabled( qboolean enabled );

static qboolean rustTapDirty = qfalse;

void Oracle_TapClear( void ) {
	rustTapDirty = qfalse;
}

void Oracle_TapEnable( qboolean enable ) {
	S_Rust_SetTapEnabled( enable );
}

int Oracle_TapCollect( oracle_tap_t *out, int max_out ) {
	idt3_snd_engine_t *eng = S_Rust_GetEngine();
	size_t count = 0;
	const idt3_snd_tap_t *src;
	int n, i;

	(void)rustTapDirty;
	if ( !eng ) {
		return 0;
	}
	src = idt3_rs_snd_tap_entries( eng, &count );
	n = (int)count < max_out ? (int)count : max_out;
	for ( i = 0; i < n; i++ ) {
		out[i].kind = src[i].kind;
		out[i].slot = src[i].slot;
		out[i].sound_id = src[i].sound_id;
		out[i].entity = src[i].entity;
		out[i].ent_channel = src[i].ent_channel;
		out[i].left_gain = src[i].left_gain;
		out[i].right_gain = src[i].right_gain;
		out[i].sample_pos = src[i].sample_pos;
		out[i].sample_count = src[i].sample_count;
		out[i].doppler_scale = src[i].doppler_scale;
	}
	return n;
}

void Oracle_ResetStaticClock( void ) {}
