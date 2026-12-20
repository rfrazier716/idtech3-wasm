/*
 * idtech3-wasm: the Rust message codec (rust/netcode) as C sees it. The other
 * side is binder/src/message.rs; keep the two in step.
 */
#ifndef MSG_RUST_H
#define MSG_RUST_H

#include "q_shared.h"
#include "qcommon.h"

// What a message contained, for cl_shownet. Bit n of the masks is field n.
typedef struct {
	uint64_t	values;			// fields sent with a value
	uint64_t	fullFloats;		// floats among them sent in 32 bits
	uint32_t	tables;			// stats, persistant, ammo, powerups
	int			start;			// readcount before the first field, entities only
} idt3_msg_update_t;

typedef struct {
	const char	*name;
	uint32_t	word;			// position in the state, in 32-bit words
	uint32_t	isFloat;
} idt3_msg_field_t;

_Static_assert( sizeof( msg_t ) == 32 && offsetof( msg_t, data ) == 12,
	"Message in binder/src/message.rs" );
_Static_assert( sizeof( idt3_msg_update_t ) == 24 && offsetof( idt3_msg_update_t, start ) == 20,
	"Update in binder/src/message.rs" );
_Static_assert( sizeof( idt3_msg_field_t ) == 12, "FieldInfo in binder/src/message.rs" );
_Static_assert( sizeof( entityState_t ) == 208 && sizeof( playerState_t ) == 468
	&& sizeof( usercmd_t ) == 24 && offsetof( usercmd_t, weapon ) == 20,
	"states in rust/abi/src/state.rs" );

enum {
	IDT3_MSG_REFUSED,
	IDT3_MSG_CHANGED,
	IDT3_MSG_UNCHANGED,
	IDT3_MSG_REMOVED
};

void	idt3_rs_msg_write_bits( msg_t *msg, uint32_t value, uint32_t bits );
int		idt3_rs_msg_read_bits( msg_t *msg, uint32_t bits, int isSigned );
void	idt3_rs_msg_write_data( msg_t *msg, const void *data, size_t length );
void	idt3_rs_msg_read_data( msg_t *msg, void *data, size_t length );
void	idt3_rs_msg_write_text( msg_t *msg, const char *text, size_t length );
void	idt3_rs_msg_read_text( msg_t *msg, char *text, size_t capacity, int line );
int		idt3_rs_msg_text_key( const char *text, size_t length );
void	idt3_rs_msg_write_command( msg_t *msg, int key, const usercmd_t *from, const usercmd_t *to );
void	idt3_rs_msg_read_command( msg_t *msg, int key, const usercmd_t *from, usercmd_t *to );
int		idt3_rs_msg_write_entity( msg_t *msg, const entityState_t *from, const entityState_t *to,
			int always );
int		idt3_rs_msg_read_entity( msg_t *msg, const entityState_t *from, entityState_t *to,
			uint32_t number, idt3_msg_update_t *update );
void	idt3_rs_msg_write_player( msg_t *msg, const playerState_t *from, const playerState_t *to );
int		idt3_rs_msg_read_player( msg_t *msg, const playerState_t *from, playerState_t *to,
			idt3_msg_update_t *update );
void	idt3_rs_msg_field( int ofPlayer, uint32_t n, idt3_msg_field_t *info );
size_t	idt3_rs_packet_recode( byte *data, size_t size, size_t capacity, int compress );

#endif
