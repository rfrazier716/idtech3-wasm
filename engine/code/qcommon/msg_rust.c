/*
 * idtech3-wasm: the MSG_* and Huff_* interface on top of the Rust codec
 * (rust/netcode). Replaces msg.c and huffman.c, which stay in the tree as the
 * reference. What is left here: msg_t itself, errors, and cl_shownet output.
 */
#include "msg_rust.h"

extern cvar_t *cl_shownet;

void MSG_Init( msg_t *buf, byte *data, int length ) {
	Com_Memset( buf, 0, sizeof( *buf ) );
	buf->data = data;
	buf->maxsize = length;
}

void MSG_InitOOB( msg_t *buf, byte *data, int length ) {
	MSG_Init( buf, data, length );
	buf->oob = qtrue;
}

void MSG_Clear( msg_t *buf ) {
	buf->cursize = 0;
	buf->overflowed = qfalse;
	buf->bit = 0;
}

void MSG_Bitstream( msg_t *buf ) {
	buf->oob = qfalse;
}

void MSG_BeginReading( msg_t *msg ) {
	msg->readcount = 0;
	msg->bit = 0;
	msg->oob = qfalse;
}

void MSG_BeginReadingOOB( msg_t *msg ) {
	MSG_BeginReading( msg );
	msg->oob = qtrue;
}

void MSG_Copy( msg_t *buf, byte *data, int length, msg_t *src ) {
	if ( length < src->cursize ) {
		Com_Error( ERR_DROP, "MSG_Copy: can't copy into a smaller msg_t buffer" );
	}
	*buf = *src;
	buf->data = data;
	Com_Memcpy( data, src->data, src->cursize );
}

// negative sizes stand for signed values
static int BitCount( const msg_t *msg, int bits ) {
	const int count = abs( bits );

	if ( bits == 0 || bits < -31 || bits > 32 ) {
		Com_Error( ERR_DROP, "MSG: bad bits %i", bits );
	}
	if ( msg->oob && count != 8 && count != 16 && count != 32 ) {
		Com_Error( ERR_DROP, "MSG: %i bits in an out of band message", bits );
	}
	return count;
}

void MSG_WriteBits( msg_t *msg, int value, int bits ) {
	idt3_rs_msg_write_bits( msg, value, BitCount( msg, bits ) );
}

int MSG_ReadBits( msg_t *msg, int bits ) {
	return idt3_rs_msg_read_bits( msg, BitCount( msg, bits ), bits < 0 );
}

void MSG_WriteByte( msg_t *sb, int c ) {
	idt3_rs_msg_write_bits( sb, c, 8 );
}

void MSG_WriteShort( msg_t *sb, int c ) {
	idt3_rs_msg_write_bits( sb, c, 16 );
}

void MSG_WriteLong( msg_t *sb, int c ) {
	idt3_rs_msg_write_bits( sb, c, 32 );
}

void MSG_WriteData( msg_t *buf, const void *data, int length ) {
	if ( length > 0 ) {
		idt3_rs_msg_write_data( buf, data, length );
	}
}

static void WriteText( msg_t *sb, const char *s, int capacity, const char *tooLong ) {
	size_t length = s ? strlen( s ) : 0;

	if ( length >= capacity ) {
		Com_Printf( "%s", tooLong );
		length = 0;
	}
	idt3_rs_msg_write_text( sb, s ? s : "", length );
}

void MSG_WriteString( msg_t *sb, const char *s ) {
	WriteText( sb, s, MAX_STRING_CHARS, "MSG_WriteString: MAX_STRING_CHARS" );
}

void MSG_WriteBigString( msg_t *sb, const char *s ) {
	WriteText( sb, s, BIG_INFO_STRING, "MSG_WriteString: BIG_INFO_STRING" );
}

// All of these return -1 if no more characters are available.
static int OrEnd( const msg_t *msg, int value ) {
	return msg->readcount > msg->cursize ? -1 : value;
}

int MSG_ReadByte( msg_t *msg ) {
	const int value = idt3_rs_msg_read_bits( msg, 8, qfalse );
	return OrEnd( msg, (byte)value );
}

int MSG_ReadShort( msg_t *msg ) {
	const int value = idt3_rs_msg_read_bits( msg, 16, qfalse );
	return OrEnd( msg, (short)value );
}

int MSG_ReadLong( msg_t *msg ) {
	const int value = idt3_rs_msg_read_bits( msg, 32, qfalse );
	return OrEnd( msg, value );
}

int MSG_LookaheadByte( msg_t *msg ) {
	msg_t ahead = *msg;
	return MSG_ReadByte( &ahead );
}

void MSG_ReadData( msg_t *msg, void *data, int len ) {
	if ( len > 0 ) {
		idt3_rs_msg_read_data( msg, data, len );
	}
}

// Each of these keeps its result until it is called again.
char *MSG_ReadString( msg_t *msg ) {
	static char string[MAX_STRING_CHARS];
	idt3_rs_msg_read_text( msg, string, sizeof( string ), qfalse );
	return string;
}

char *MSG_ReadBigString( msg_t *msg ) {
	static char string[BIG_INFO_STRING];
	idt3_rs_msg_read_text( msg, string, sizeof( string ), qfalse );
	return string;
}

char *MSG_ReadStringLine( msg_t *msg ) {
	static char string[MAX_STRING_CHARS];
	idt3_rs_msg_read_text( msg, string, sizeof( string ), qtrue );
	return string;
}

int MSG_HashKey( const char *string, int maxlen ) {
	int length = 0;

	while ( length < maxlen && string[length] ) {
		length++;
	}
	return idt3_rs_msg_text_key( string, length );
}

void MSG_WriteDeltaUsercmdKey( msg_t *msg, int key, usercmd_t *from, usercmd_t *to ) {
	idt3_rs_msg_write_command( msg, key, from, to );
}

void MSG_ReadDeltaUsercmdKey( msg_t *msg, int key, usercmd_t *from, usercmd_t *to ) {
	idt3_rs_msg_read_command( msg, key, from, to );
}

void MSG_WriteDeltaEntity( msg_t *msg, entityState_t *from, entityState_t *to, qboolean force ) {
	if ( !from && !to ) {
		return;
	}
	if ( idt3_rs_msg_write_entity( msg, from, to, force ) == IDT3_MSG_REFUSED ) {
		Com_Error( ERR_FATAL, "MSG_WriteDeltaEntity: Bad entity number: %i", to->number );
	}
}

// cl_shownet 2 and up shows everything, the negative value one kind of state
static qboolean Shown( int only ) {
	return cl_shownet && ( cl_shownet->integer >= 2 || cl_shownet->integer == only );
}

// Only differences of this are shown. It counts every bit twice, as it always
// did.
static int ShownPosition( const msg_t *msg ) {
	return msg->bit ? ( msg->readcount - 1 ) * 8 + msg->bit : msg->readcount * 8;
}

static void PrintFields( qboolean ofPlayer, const void *state, const idt3_msg_update_t *update ) {
	idt3_msg_field_t field;
	int i;

	for ( i = 0; i < 64; i++ ) {
		floatint_t value;

		if ( !( update->values >> i & 1 ) ) {
			continue;
		}
		idt3_rs_msg_field( ofPlayer, i, &field );
		value.i = ( (const int *)state )[field.word];
		if ( update->fullFloats >> i & 1 ) {
			Com_Printf( "%s:%f ", field.name, value.f );
		} else {
			Com_Printf( "%s:%i ", field.name, field.isFloat ? (int)value.f : value.i );
		}
	}
}

void MSG_ReadDeltaEntity( msg_t *msg, entityState_t *from, entityState_t *to, int number ) {
	const int startBit = ShownPosition( msg );
	const int oldNumber = to->number;
	idt3_msg_update_t update;

	if ( number < 0 || number >= MAX_GENTITIES ) {
		Com_Error( ERR_DROP, "Bad delta entity number: %i", number );
	}
	switch ( idt3_rs_msg_read_entity( msg, from, to, number, &update ) ) {
	case IDT3_MSG_REFUSED:
		Com_Error( ERR_DROP, "invalid entityState field count" );
	case IDT3_MSG_REMOVED:
		if ( Shown( -1 ) ) {
			Com_Printf( "%3i: #%-3i remove\n", msg->readcount, number );
		}
		break;
	case IDT3_MSG_CHANGED:
		if ( Shown( -1 ) ) {
			Com_Printf( "%3i: #%-3i ", update.start, oldNumber );
			PrintFields( qfalse, to, &update );
			Com_Printf( " (%i bits)\n", ShownPosition( msg ) - startBit );
		}
		break;
	}
}

void MSG_WriteDeltaPlayerstate( msg_t *msg, playerState_t *from, playerState_t *to ) {
	idt3_rs_msg_write_player( msg, from, to );
}

void MSG_ReadDeltaPlayerstate( msg_t *msg, playerState_t *from, playerState_t *to ) {
	static const char *const tables[] = { "PS_STATS", "PS_PERSISTANT", "PS_AMMO", "PS_POWERUPS" };
	const int startBit = ShownPosition( msg );
	idt3_msg_update_t update;
	int i;

	if ( Shown( -2 ) ) {
		Com_Printf( "%3i: playerstate ", msg->readcount );
	}
	if ( idt3_rs_msg_read_player( msg, from, to, &update ) == IDT3_MSG_REFUSED ) {
		Com_Error( ERR_DROP, "invalid playerState field count" );
	}
	if ( !Shown( -2 ) ) {
		return;
	}
	PrintFields( qtrue, to, &update );
	for ( i = 0; i < ARRAY_LEN( tables ); i++ ) {
		if ( cl_shownet->integer == 4 && update.tables >> i & 1 ) {
			Com_Printf( "%s ", tables[i] );
		}
	}
	Com_Printf( " (%i bits)\n", ShownPosition( msg ) - startBit );
}

// The statistics behind the changeVectors command were already disabled in
// msg.c, so it never printed anything.
void MSG_ReportChangeVectors_f( void ) {
}

static void Recode( msg_t *msg, int offset, size_t capacity, int compress ) {
	if ( msg->cursize > offset ) {
		msg->cursize = offset + idt3_rs_packet_recode( msg->data + offset,
			msg->cursize - offset, capacity, compress );
	}
}

// The only caller leaves maxsize unset. The result is at most 3 bytes longer
// than the input, and its buffer has twice the size of any message.
void Huff_Compress( msg_t *msg, int offset ) {
	Recode( msg, offset, msg->cursize - offset + 3, qtrue );
}

void Huff_Decompress( msg_t *msg, int offset ) {
	Recode( msg, offset, msg->maxsize - offset, qfalse );
}
