/* Drives the MSG_* and Huff_* interface and prints what it does, one line per
 * case. check.py links it once with msg.c and huffman.c and once with the Rust
 * codec; the two outputs must be equal.
 *
 * Usage: driver FAULT PART [DEMO...]
 * FAULT is 0, or the number of a place (see `flip`) at which one bit of a
 * result is flipped, to show that the comparison notices it. Only one in PART generated cases runs. */
#include <setjmp.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include "qcommon/q_shared.h"
#include "qcommon/qcommon.h"

#define WORDS( type ) ( sizeof( type ) / 4 )
#define SIZE MAX_MSGLEN

static cvar_t shownet;
cvar_t *cl_shownet = &shownet;
static jmp_buf drop;
static int fault, part;
static uint64_t hash;

/* ---------------------------------------------------------------- engine */

static void Note( const void *data, int length ) {
	const byte *b = data;
	while ( length-- > 0 ) {
		hash = ( hash ^ *b++ ) * 0x100000001b3ull;
	}
}
static void NoteInt( int value ) { Note( &value, 4 ); }

void QDECL Com_Printf( const char *fmt, ... ) {
	char text[2048];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( text, sizeof( text ), fmt, ap );
	va_end( ap );
	Note( text, strlen( text ) );
}
void QDECL Com_Error( int level, const char *fmt, ... ) {
	char text[1024];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( text, sizeof( text ), fmt, ap );
	va_end( ap );
	NoteInt( level );
	Note( text, strlen( text ) );
	longjmp( drop, 1 );
}
void Q_strncpyz( char *dest, const char *src, int size ) {
	strncpy( dest, src, size - 1 );
	dest[size - 1] = 0;
}
#undef Com_Memset
#undef Com_Memcpy
void Com_Memset( void *d, const int v, const size_t n ) { memset( d, v, n ); }
void Com_Memcpy( void *d, const void *s, const size_t n ) { memcpy( d, s, n ); }

/* ----------------------------------------------------------------- cases */

static uint32_t seed = 1;
static uint32_t Random( void ) {
	seed ^= seed << 13;
	seed ^= seed >> 17;
	seed ^= seed << 5;
	return seed * 0x9e3779b1u >> 3 ^ seed;
}
static int Below( int n ) { return Random() % n; }

/* Places: 1 + word of a decoded entity, 101 + word of a decoded player
 * state, 301 + word of a decoded command, 401 encoded bytes, 402 values,
 * 403 text, 404 packets. */
static void flip( int place, void *data ) {
	if ( fault == place ) {
		*(byte *)data ^= 1;
		fault = 0;
	}
}
static void flipWords( int first, void *state, int words ) {
	if ( fault >= first && fault < first + words ) {
		flip( fault, (int *)state + fault - first );
	}
}

static void NoteMessage( msg_t *m ) {
	if ( m->cursize > 0 ) {
		flip( 401, m->data );
	}
	NoteInt( m->overflowed );
	NoteInt( m->cursize );
	NoteInt( m->bit );
	NoteInt( m->readcount );
	Note( m->data, m->cursize );
}
static void Line( const char *what, int n ) {
	printf( "%s %d %016llx\n", what, n, (unsigned long long)hash );
	hash = 0xcbf29ce484222325ull;
}

static int Width( void ) { return 1 + Below( 32 ); }
/* the only signed sizes in use */
static int AnyWidth( void ) { return Below( 8 ) ? Width() : Below( 2 ) ? -8 : -16; }

/* Values at the edges of what the codec distinguishes. */
static int Value( void ) {
	static const float floats[] = { -0.0f, 1, -1, 4095, 4096, -4096, -4097, 0.5f, -4096.5f,
		2147483648.0f, -2147483648.0f, 1e30f, 1.0f / 0.0f, -1.0f / 0.0f, 0.0f / 0.0f, 1e-40f };
	floatint_t f;
	switch ( Below( 6 ) ) {
	case 0: return 0;
	case 1: f.f = floats[Below( ARRAY_LEN( floats ) )]; return f.i;
	case 2: f.f = Below( 10000 ) - 5000; return f.i;
	case 3: f.f = ( Below( 2000000 ) - 1000000 ) / 64.0f; return f.i;
	case 4: return Below( 1000 ) - 500;
	default: return Random();
	}
}
static void Change( void *to, int words, int changes ) {
	while ( changes-- > 0 ) {
		( (int *)to )[Below( words )] = Value();
	}
}

static void Garbage( msg_t *m, byte *data, int length ) {
	int i;
	const int mask = Below( 3 ) ? 255 : 1 << Below( 8 );
	for ( i = 0; i < SIZE; i++ ) {
		data[i] = i < length ? Random() & mask : 0x5a;
	}
	MSG_Init( m, data, SIZE );
	m->cursize = length;
}
/* Cuts off or damages a message now and then. */
static void Damage( msg_t *m ) {
	if ( m->cursize > 0 && !Below( 3 ) ) {
		if ( Below( 2 ) ) {
			m->cursize = Below( m->cursize );
		} else {
			m->data[Below( m->cursize )] ^= 1 << Below( 8 );
		}
	}
}

static void ReadValues( msg_t *m, int count, qboolean oob ) {
	while ( count-- > 0 ) {
		int v;
		switch ( Below( 6 ) ) {
		case 0: v = MSG_ReadByte( m ); break;
		case 1: v = MSG_ReadShort( m ); break;
		case 2: v = MSG_ReadLong( m ); break;
		case 3: v = MSG_LookaheadByte( m ); break;
		default: v = MSG_ReadBits( m, oob ? 8 << Below( 3 ) : AnyWidth() ); break;
		}
		flip( 402, &v );
		NoteInt( v );
		NoteInt( m->readcount );
		NoteInt( m->bit );
	}
}

static byte data[SIZE], copy[SIZE];

static void Values( int n ) {
	msg_t m, c;
	const qboolean oob = n % 4 == 0;
	const int count = 1 + Below( 60 );
	int i;

	memset( data, 0xa5, SIZE );
	if ( oob ) {
		MSG_InitOOB( &m, data, 1 + Below( 300 ) );
	} else {
		MSG_Init( &m, data, 1 + Below( 300 ) );
	}
	for ( i = 0; i < count; i++ ) {
		const int v = Value();
		switch ( Below( 6 ) ) {
		case 0: MSG_WriteByte( &m, v ); break;
		case 1: MSG_WriteShort( &m, v ); break;
		case 2: MSG_WriteLong( &m, v ); break;
		case 3: MSG_WriteData( &m, &v, Below( 5 ) ); break;
		default: MSG_WriteBits( &m, v, oob ? 8 << Below( 3 ) : AnyWidth() ); break;
		}
		NoteMessage( &m );
		/* what the server does with a snapshot that does not fit */
		if ( m.overflowed && !Below( 4 ) ) {
			MSG_Clear( &m );
		}
	}
	Note( data, 320 );
	MSG_Copy( &c, copy, SIZE, &m );
	Damage( &c );
	if ( oob ) {
		MSG_BeginReadingOOB( &c );
	} else {
		MSG_BeginReading( &c );
	}
	ReadValues( &c, count + 5, oob );
	/* packets start out of band and go on as a bitstream */
	MSG_InitOOB( &m, data, 200 );
	MSG_WriteLong( &m, n );
	MSG_Bitstream( &m );
	MSG_WriteLong( &m, n );
	MSG_WriteBits( &m, n, 10 );
	NoteMessage( &m );
	MSG_BeginReadingOOB( &m );
	NoteInt( MSG_ReadLong( &m ) );
	MSG_Bitstream( &m );
	ReadValues( &m, 4, qfalse );
	if ( n % 50 == 0 ) {
		MSG_Copy( &c, copy, m.cursize - 1, &m ); /* an error */
	}
}

static void Corrupt( int n ) {
	msg_t m;
	byte rest[64];
	Garbage( &m, data, Below( 80 ) );
	ReadValues( &m, 40, qfalse );
	MSG_BeginReading( &m );
	MSG_ReadData( &m, rest, sizeof( rest ) );
	Note( rest, sizeof( rest ) );
	NoteMessage( &m );
}

static void Text( int n ) {
	static char text[BIG_INFO_STRING + 100];
	static const int lengths[] = { 0, 1, 1022, 1023, 1024, 8190, 8191, 8192 };
	const int length = n < 8 ? lengths[n] : Below( Below( 8 ) ? 80 : 9000 );
	msg_t m;
	char *s;
	int i;

	for ( i = 0; i < length; i++ ) {
		text[i] = Below( 10 ) ? 32 + Below( 90 ) : 1 + Below( 255 );
	}
	text[length] = 0;
	NoteInt( MSG_HashKey( text, Below( 2 ) ? 32 : Below( 2000 ) ) );
	MSG_Init( &m, data, Below( 4 ) ? SIZE : 1 + Below( 200 ) );
	MSG_WriteString( &m, text );
	MSG_WriteBigString( &m, text );
	MSG_WriteString( &m, NULL );
	MSG_WriteBigString( &m, text );
	NoteMessage( &m );
	Damage( &m );
	MSG_BeginReading( &m );
	for ( i = 0; i < 12; i++ ) {
		const int how = Below( 3 );
		s = how == 0 ? MSG_ReadString( &m ) : how == 1 ? MSG_ReadBigString( &m )
			: MSG_ReadStringLine( &m );
		if ( *s ) {
			flip( 403, s );
		}
		NoteInt( strlen( s ) );
		Note( s, strlen( s ) );
		NoteInt( m.readcount );
		NoteInt( m.bit );
	}
}

static void Commands( int n ) {
	usercmd_t from, to, got;
	msg_t m;
	const int key = Random();
	int i;

	MSG_Init( &m, data, Below( 10 ) ? SIZE : 20 );
	memset( &from, 0, sizeof( from ) );
	Change( &from, WORDS( from ), Below( 8 ) );
	to = from;
	for ( i = 0; i < 4; i++ ) {
		to.serverTime += Below( 600 ) - 100;
		Change( &to, WORDS( to ), Below( 5 ) );
		MSG_WriteDeltaUsercmdKey( &m, key, &from, &to );
	}
	NoteMessage( &m );
	Damage( &m );
	MSG_BeginReading( &m );
	for ( i = 0; i < 4; i++ ) {
		MSG_ReadDeltaUsercmdKey( &m, key, &from, i == 3 ? &from : &got );
		flipWords( 301, &got, WORDS( got ) );
		Note( &got, sizeof( got ) );
		Note( &from, sizeof( from ) );
		NoteInt( m.readcount );
		NoteInt( m.bit );
	}
}

static void Entities( int n ) {
	entityState_t from, to, got;
	msg_t m;
	int i;

	MSG_Init( &m, data, Below( 10 ) ? SIZE : 1 + Below( 100 ) );
	memset( &from, 0, sizeof( from ) );
	Change( &from, WORDS( from ), Below( 2 ) * Below( 80 ) );
	from.number = Below( MAX_GENTITIES );
	to = from;
	Change( &to, WORDS( to ), Below( 2 ) * Below( Below( 2 ) ? 4 : 200 ) );
	to.number = n % 200 ? Below( MAX_GENTITIES ) : Below( 2 ) ? -1 : MAX_GENTITIES;
	MSG_WriteDeltaEntity( &m, &from, Below( 10 ) ? &to : NULL, Below( 2 ) );
	MSG_WriteDeltaEntity( &m, NULL, NULL, qtrue );
	NoteMessage( &m );
	Damage( &m );
	if ( n % 5 == 0 ) {
		Garbage( &m, data, Below( 300 ) );
	}
	MSG_BeginReading( &m );
	for ( i = 0; i < 3; i++ ) {
		const int number = MSG_ReadBits( &m, GENTITYNUM_BITS );
		entityState_t *const into = i == 2 ? &from : &got;
		memset( &got, 0x11, sizeof( got ) );
		MSG_ReadDeltaEntity( &m, &from, into, number );
		flipWords( 1, into, WORDS( *into ) );
		Note( into, sizeof( *into ) );
		NoteInt( m.readcount );
		NoteInt( m.bit );
	}
}

static void Players( int n ) {
	playerState_t from, to, got;
	msg_t m;
	int i;

	MSG_Init( &m, data, Below( 10 ) ? SIZE : 1 + Below( 200 ) );
	memset( &from, 0, sizeof( from ) );
	Change( &from, WORDS( from ), Below( 2 ) * Below( 150 ) );
	to = from;
	Change( &to, WORDS( to ), Below( Below( 2 ) ? 6 : 400 ) );
	MSG_WriteDeltaPlayerstate( &m, n % 3 ? &from : NULL, &to );
	NoteMessage( &m );
	Damage( &m );
	if ( n % 5 == 0 ) {
		Garbage( &m, data, Below( 500 ) );
	}
	MSG_BeginReading( &m );
	for ( i = 0; i < 2; i++ ) {
		memset( &got, 0x11, sizeof( got ) );
		MSG_ReadDeltaPlayerstate( &m, n % 3 ? &from : NULL, &got );
		flipWords( 101, &got, WORDS( got ) );
		Note( &got, sizeof( got ) );
		NoteInt( m.readcount );
		NoteInt( m.bit );
	}
}

/* Like NET_OutOfBandData and SV_ConnectionlessPacket. */
static void Packets( int n ) {
	static byte big[SIZE * 2];
	static const char letters[] = "\\connect name rate snaps model cg_0123456789";
	const int kind = Below( 4 );
	const int size = n < 40 ? n : Below( Below( 20 ) ? 600 : SIZE - 12 );
	msg_t m;
	int i;

	memset( big, 0, sizeof( big ) );
	memset( &m, 0xcc, sizeof( m ) ); /* the caller sets nothing else */
	for ( i = 0; i < size; i++ ) {
		big[12 + i] = kind == 0 ? Random() : kind == 1 ? Below( 2 + n % 7 )
			: letters[Below( sizeof( letters ) - 1 )];
	}
	m.data = big;
	m.cursize = 12 + size;
	Huff_Compress( &m, 12 );
	if ( size > 0 ) {
		flip( 404, big + 12 );
	}
	NoteInt( m.cursize );
	Note( big, m.cursize );

	m.maxsize = Below( 4 ) ? SIZE : m.cursize;
	if ( m.cursize > 12 && !Below( 3 ) ) {
		if ( Below( 2 ) ) {
			m.cursize = 12 + Below( m.cursize - 12 );
		} else {
			big[12 + Below( m.cursize - 12 )] ^= 1 << Below( 8 );
		}
	}
	Huff_Decompress( &m, 12 );
	NoteInt( m.cursize );
	Note( big, m.cursize );
}

static void Run( const char *name, void (*one)( int ), int count ) {
	static const int levels[] = { 0, 0, 0, 1, 2, 3, 4, -1, -2 };
	int i;
	for ( i = 0; i < count / part; i++ ) {
		seed = i * 2654435761u + 12345;
		shownet.integer = levels[i % ARRAY_LEN( levels )];
		if ( !setjmp( drop ) ) {
			one( i );
		}
		Line( name, i );
	}
}

/* ----------------------------------------------------------------- demos */

#define RING 4096
typedef struct {
	int				number, count;
	playerState_t	ps;
	entityState_t	entities[MAX_SNAPSHOT_ENTITIES * 2];
} frame_t;
static frame_t frames[PACKET_BACKUP], none;
static entityState_t baselines[MAX_GENTITIES + 1];
static int snapshots, updates, illegible;

/* The state by state differences, as SV_EmitPacketEntities sends them. */
static void Encode( frame_t *from, frame_t *to, qboolean first ) {
	msg_t m;
	int o = 0, n = 0;

	MSG_Init( &m, copy, SIZE );
	MSG_WriteDeltaPlayerstate( &m, first ? NULL : &from->ps, &to->ps );
	while ( o < from->count || n < to->count ) {
		const int a = o < from->count ? from->entities[o].number : 9999;
		const int b = n < to->count ? to->entities[n].number : 9999;
		if ( a == b ) {
			MSG_WriteDeltaEntity( &m, &from->entities[o++], &to->entities[n++], qfalse );
		} else if ( b < a ) {
			MSG_WriteDeltaEntity( &m, &baselines[b], &to->entities[n++], qtrue );
		} else {
			MSG_WriteDeltaEntity( &m, &from->entities[o++], NULL, qtrue );
		}
	}
	MSG_WriteBits( &m, MAX_GENTITIES - 1, GENTITYNUM_BITS );
	NoteMessage( &m );
}

static void Snapshot( msg_t *m, int sequence ) {
	frame_t *to = &frames[sequence % PACKET_BACKUP], *from = &none;
	static frame_t now;
	byte area[256];
	int delta, length, o = 0;

	NoteInt( MSG_ReadLong( m ) );
	delta = MSG_ReadByte( m );
	NoteInt( MSG_ReadByte( m ) );
	length = MSG_ReadByte( m );
	MSG_ReadData( m, area, length );
	Note( area, length );
	if ( delta ) {
		from = &frames[( sequence - delta ) % PACKET_BACKUP];
		if ( from->number != sequence - delta ) {
			Com_Error( ERR_DROP, "delta from a missing snapshot" );
		}
	}
	now.number = sequence;
	now.count = 0;
	MSG_ReadDeltaPlayerstate( m, delta ? &from->ps : NULL, &now.ps );
	Note( &now.ps, sizeof( now.ps ) );
	for ( ;; ) {
		const int number = MSG_ReadBits( m, GENTITYNUM_BITS );
		entityState_t *into = &now.entities[now.count];
		while ( o < from->count && from->entities[o].number < number ) {
			now.entities[now.count++] = from->entities[o++];
		}
		if ( number == MAX_GENTITIES - 1 ) {
			break;
		}
		if ( m->readcount > m->cursize || now.count > MAX_SNAPSHOT_ENTITIES ) {
			Com_Error( ERR_DROP, "end of message" );
		}
		into = &now.entities[now.count];
		if ( o < from->count && from->entities[o].number == number ) {
			MSG_ReadDeltaEntity( m, &from->entities[o++], into, number );
		} else {
			MSG_ReadDeltaEntity( m, &baselines[number], into, number );
		}
		if ( into->number != MAX_GENTITIES - 1 ) {
			now.count++;
		}
		updates++;
	}
	Note( now.entities, now.count * sizeof( now.entities[0] ) );
	Encode( from, &now, !delta );
	*to = now;
	snapshots++;
}

static void Message( msg_t *m, int sequence ) {
	MSG_Bitstream( m );
	NoteInt( MSG_ReadLong( m ) );
	for ( ;; ) {
		const int command = MSG_ReadByte( m );
		char *s;
		switch ( command ) {
		case svc_EOF:
			return;
		case svc_nop:
			break;
		case svc_serverCommand:
			NoteInt( MSG_ReadLong( m ) );
			s = MSG_ReadString( m );
			Note( s, strlen( s ) );
			NoteInt( MSG_HashKey( s, 32 ) );
			break;
		case svc_gamestate:
			NoteInt( MSG_ReadLong( m ) );
			memset( baselines, 0, sizeof( baselines ) );
			memset( frames, 0, sizeof( frames ) );
			for ( ;; ) {
				const int entry = MSG_ReadByte( m );
				if ( entry == svc_EOF ) {
					break;
				} else if ( entry == svc_configstring ) {
					NoteInt( MSG_ReadShort( m ) );
					s = MSG_ReadBigString( m );
					Note( s, strlen( s ) );
				} else if ( entry == svc_baseline ) {
					const int number = MSG_ReadBits( m, GENTITYNUM_BITS );
					entityState_t zero;
					memset( &zero, 0, sizeof( zero ) );
					MSG_ReadDeltaEntity( m, &zero, &baselines[number], number );
					Note( &baselines[number], sizeof( zero ) );
				} else {
					Com_Error( ERR_DROP, "bad gamestate" );
				}
			}
			NoteInt( MSG_ReadLong( m ) );
			NoteInt( MSG_ReadLong( m ) );
			break;
		case svc_snapshot:
			Snapshot( m, sequence );
			break;
		default:
			Com_Error( ERR_DROP, "illegible message" );
		}
	}
}

static void Demo( const char *path ) {
	FILE *f = fopen( path, "rb" );
	int header[2], n = 0;

	if ( !f ) {
		printf( "cannot open %s\n", path );
		exit( 2 );
	}
	shownet.integer = 4; /* print every field */
	while ( fread( header, 4, 2, f ) == 2 && header[1] >= 0 && header[1] <= SIZE ) {
		msg_t m;
		MSG_Init( &m, data, SIZE );
		m.cursize = fread( data, 1, header[1], f );
		if ( setjmp( drop ) ) {
			illegible++;
		} else {
			Message( &m, header[0] );
		}
		NoteInt( m.readcount );
		NoteInt( m.bit );
		Line( "demo", n++ );
	}
	fclose( f );
}

int main( int argc, char **argv ) {
	int i;

	fault = atoi( argv[1] );
	part = atoi( argv[2] );
	Line( "start", 0 );
	Run( "values", Values, 4000 );
	Run( "corrupt", Corrupt, 4000 );
	Run( "text", Text, 1000 );
	Run( "commands", Commands, 4000 );
	Run( "entities", Entities, 12000 );
	Run( "players", Players, 12000 );
	Run( "packets", Packets, 1500 );
	for ( i = 3; i < argc; i++ ) {
		Demo( argv[i] );
	}
	printf( "total: %d snapshots, %d entity updates, %d illegible\n",
		snapshots, updates, illegible );
	return 0;
}
