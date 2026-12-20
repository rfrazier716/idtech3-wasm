/* A codec that does nothing, for the negative test. */
#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"

void MSG_Init( msg_t *m, byte *data, int length ) {
	memset( m, 0, sizeof( *m ) );
	m->data = data;
	m->maxsize = length;
}
void MSG_InitOOB( msg_t *m, byte *data, int length ) { MSG_Init( m, data, length ); }
void MSG_Clear( msg_t *m ) {}
void MSG_Bitstream( msg_t *m ) {}
void MSG_BeginReading( msg_t *m ) {}
void MSG_BeginReadingOOB( msg_t *m ) {}
void MSG_Copy( msg_t *m, byte *data, int length, msg_t *src ) { MSG_Init( m, data, length ); }
void MSG_WriteBits( msg_t *m, int value, int bits ) {}
void MSG_WriteByte( msg_t *m, int c ) {}
void MSG_WriteShort( msg_t *m, int c ) {}
void MSG_WriteLong( msg_t *m, int c ) {}
void MSG_WriteData( msg_t *m, const void *data, int length ) {}
void MSG_WriteString( msg_t *m, const char *s ) {}
void MSG_WriteBigString( msg_t *m, const char *s ) {}
int MSG_ReadBits( msg_t *m, int bits ) { return MAX_GENTITIES - 1; }
int MSG_ReadByte( msg_t *m ) { return svc_EOF; }
int MSG_ReadShort( msg_t *m ) { return 0; }
int MSG_ReadLong( msg_t *m ) { return 0; }
int MSG_LookaheadByte( msg_t *m ) { return 0; }
void MSG_ReadData( msg_t *m, void *data, int length ) {}
char *MSG_ReadString( msg_t *m ) { return ""; }
char *MSG_ReadBigString( msg_t *m ) { return ""; }
char *MSG_ReadStringLine( msg_t *m ) { return ""; }
int MSG_HashKey( const char *s, int length ) { return 0; }
void MSG_WriteDeltaUsercmdKey( msg_t *m, int key, usercmd_t *from, usercmd_t *to ) {}
void MSG_ReadDeltaUsercmdKey( msg_t *m, int key, usercmd_t *from, usercmd_t *to ) {}
void MSG_WriteDeltaEntity( msg_t *m, entityState_t *from, entityState_t *to, qboolean force ) {}
void MSG_ReadDeltaEntity( msg_t *m, entityState_t *from, entityState_t *to, int number ) {}
void MSG_WriteDeltaPlayerstate( msg_t *m, playerState_t *from, playerState_t *to ) {}
void MSG_ReadDeltaPlayerstate( msg_t *m, playerState_t *from, playerState_t *to ) {}
void Huff_Compress( msg_t *m, int offset ) {}
void Huff_Decompress( msg_t *m, int offset ) {}
