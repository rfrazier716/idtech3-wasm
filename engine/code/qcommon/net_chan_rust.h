/*
 * idtech3-wasm: the packet channel (rust/netcode, channel.rs) as C sees it.
 * The other side is binder/src/channel.rs; keep the two in step.
 */
#ifndef NET_CHAN_RUST_H
#define NET_CHAN_RUST_H

#include "q_shared.h"
#include "qcommon.h"

typedef struct { int client, port, challenge, checksummed; } idt3_chan_link_t;
typedef struct { int sequence, unfinished, start, length; } idt3_chan_sending_t;
typedef struct { int sequence, dropped, fragmentSequence, fragmentLength; } idt3_chan_receiving_t;
// fragmentStart is -1 for a packet that is not a fragment
typedef struct { int sequence, fragmentStart, fragmentLength; } idt3_chan_sent_t;
typedef struct {
	int verdict, sequence, hasFragment, fragmentStart, fragmentLength, dropped;
	int size, bit, position, large;
} idt3_chan_arrival_t;

_Static_assert( sizeof( idt3_chan_link_t ) == 16 && sizeof( idt3_chan_sending_t ) == 16
	&& sizeof( idt3_chan_receiving_t ) == 16 && sizeof( idt3_chan_sent_t ) == 12
	&& sizeof( idt3_chan_arrival_t ) == 40, "structs in binder/src/channel.rs" );

enum {
	IDT3_CHAN_SPOOFED,
	IDT3_CHAN_STALE,
	IDT3_CHAN_MISSED_FRAGMENT,
	IDT3_CHAN_BAD_FRAGMENT,
	IDT3_CHAN_PARTIAL,
	IDT3_CHAN_TOO_LARGE,
	IDT3_CHAN_WHOLE,
	IDT3_CHAN_ASSEMBLED
};

size_t	idt3_rs_chan_send( const idt3_chan_link_t *link, idt3_chan_sending_t *sending,
			const byte *message, size_t length, byte *held, byte *out, size_t capacity,
			idt3_chan_sent_t *sent );
size_t	idt3_rs_chan_next_fragment( const idt3_chan_link_t *link, idt3_chan_sending_t *sending,
			const byte *held, byte *out, size_t capacity, idt3_chan_sent_t *sent );
void	idt3_rs_chan_arrive( const idt3_chan_link_t *link, idt3_chan_receiving_t *receiving,
			byte *packet, size_t size, size_t capacity, byte *pieces, size_t piecesCapacity,
			idt3_chan_arrival_t *arrival );

#endif
