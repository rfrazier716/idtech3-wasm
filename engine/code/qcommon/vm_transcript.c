/*
 * idtech3-wasm: QVM trap transcript recorder & debug guest-memory hash verifier.
 *
 * Records vmMain calls, trap calls, ABI arguments, return values, every guest
 * memory write made by traps, and every guest memory write made by the C host
 * (e.g. C server entity/client writes) between VM_Call invocations.
 *
 * In debug mode (+set harness_transcript_debug 1), hashes ALL guest memory
 * outside the trap signature table's predicted write ranges before and after
 * every trap (plus checks between-call host writes against G_LOCATE_GAME_DATA
 * shared memory regions), and reports any unpredicted write.
 */
#include "vm_local.h"
#include "vm_transcript.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>

#include "../renderercommon/tr_types.h"
#include "../game/g_public.h"
#include "../cgame/cg_public.h"
#include "../ui/ui_public.h"
#include "../botlib/botlib.h"
#include "../botlib/be_aas.h"
#include "../botlib/be_ai_chat.h"
#include "../botlib/be_ai_goal.h"
#include "../botlib/be_ai_move.h"
#include "../botlib/be_ai_weap.h"

#ifndef MAX_ITEMS
#define MAX_ITEMS 256
#endif

#include "vm_trap_table.h"

int vmTranscriptActive = 0;

/* Virtual clock state (only active when +set harness_transcript_vclock > 0). */
static int vclockStepMs = 0;
static int vclockMs = 1000;

/* Recorder configuration. */
static char     targetVmName[32];
static char     outputPath[256];
static int      debugMode = 0;
static int      faultTrapId = -1;
static FILE    *transcriptFp = NULL;
static char     transcriptIoBuf[65536];
static qboolean transcriptClosed = qfalse;

#define MAX_REC_VMS   3
#define MAX_TRAP_NEST 16
#define MAX_RANGES    8

typedef enum {
	VM_MOD_NONE = -1,
	VM_MOD_GAME = 0,
	VM_MOD_CGAME = 1,
	VM_MOD_UI = 2
} vmModKind_t;

typedef struct {
	uint32_t start;
	uint32_t end; /* exclusive */
} vmRange_t;

typedef struct {
	int                trapNum;
	const vmTrapSig_t *sig;
	int32_t            args[VM_TRAP_MAX_ARGS];
	int                nargs;
	vmRange_t          ranges[MAX_RANGES];
	int                nranges;
	qboolean           flushedCall;
	uint64_t           preHash;
	byte              *preBuf;
	size_t             preBufCap;
	size_t             preBufLen;
	byte              *debugSnap;
	size_t             debugSnapCap;
} vmTrapFrame_t;

typedef struct {
	vm_t          *vm;
	vmModKind_t    modKind;
	uint32_t       dataSize;
	byte          *afterCallShadow;
	qboolean       hasAfterCallShadow;
	/* Shared memory regions registered by G_LOCATE_GAME_DATA. */
	qboolean       hasLocateData;
	uint32_t       locateEntBase;
	uint32_t       locateEntSize;
	uint32_t       locateNumEnts;
	uint32_t       locateCliBase;
	uint32_t       locateCliSize;
	/* Active trap stack (for reentrant traps such as BOTLIB_USER_COMMAND). */
	int            trapDepth;
	vmTrapFrame_t  trapStack[MAX_TRAP_NEST];
	/* Summary counters. */
	uint64_t       enters;
	uint64_t       traps;
	uint64_t       trapWriteSpans;
	uint64_t       betweenWriteSpans;
	uint64_t       reentrantTraps;
	uint64_t       unpredictedWrites;
} vmRecState_t;

static vmRecState_t recStates[MAX_REC_VMS];

/* -------------------------------------------------------------------------
 * Table lookup helpers
 * ------------------------------------------------------------------------- */

static vmModKind_t VM_ModKindFromName( const char *name ) {
	if ( !name ) {
		return VM_MOD_NONE;
	}
	if ( !Q_stricmp( name, "qagame" ) || !Q_stricmp( name, "game" ) ) {
		return VM_MOD_GAME;
	}
	if ( !Q_stricmp( name, "cgame" ) ) {
		return VM_MOD_CGAME;
	}
	if ( !Q_stricmp( name, "ui" ) ) {
		return VM_MOD_UI;
	}
	return VM_MOD_NONE;
}

static const char *VM_ModKindName( vmModKind_t k ) {
	switch ( k ) {
	case VM_MOD_GAME:  return "qagame";
	case VM_MOD_CGAME: return "cgame";
	case VM_MOD_UI:    return "ui";
	default:           return "unknown";
	}
}

static qboolean VM_ShouldRecord( const vm_t *vm ) {
	if ( !vmTranscriptActive || !vm || transcriptClosed ) {
		return qfalse;
	}
	if ( !Q_stricmp( targetVmName, "all" ) ) {
		return qtrue;
	}
	if ( !Q_stricmp( targetVmName, "game" ) && !Q_stricmp( vm->name, "qagame" ) ) {
		return qtrue;
	}
	return !Q_stricmp( targetVmName, vm->name );
}

static const vmTrapSig_t *VM_FindTrapSig( vmModKind_t mod, int trapId ) {
	const vmTrapSig_t *arr;
	size_t n, lo, hi;

	switch ( mod ) {
	case VM_MOD_GAME:
		arr = vmTraps_game;
		n = sizeof( vmTraps_game ) / sizeof( vmTraps_game[0] );
		break;
	case VM_MOD_CGAME:
		arr = vmTraps_cgame;
		n = sizeof( vmTraps_cgame ) / sizeof( vmTraps_cgame[0] );
		break;
	case VM_MOD_UI:
		arr = vmTraps_ui;
		n = sizeof( vmTraps_ui ) / sizeof( vmTraps_ui[0] );
		break;
	default:
		return NULL;
	}

	lo = 0;
	hi = n;
	while ( lo < hi ) {
		size_t mid = lo + ( hi - lo ) / 2;
		if ( arr[mid].id == trapId ) {
			return &arr[mid];
		} else if ( arr[mid].id < trapId ) {
			lo = mid + 1;
		} else {
			hi = mid;
		}
	}
	return NULL;
}

int VM_Transcript_ExportArity( vm_t *vm, int callnum ) {
	vmModKind_t mod = VM_ModKindFromName( vm ? vm->name : NULL );
	const vmExportSig_t *arr;
	size_t n, i;

	switch ( mod ) {
	case VM_MOD_GAME:
		arr = vmExports_game;
		n = sizeof( vmExports_game ) / sizeof( vmExports_game[0] );
		break;
	case VM_MOD_CGAME:
		arr = vmExports_cgame;
		n = sizeof( vmExports_cgame ) / sizeof( vmExports_cgame[0] );
		break;
	case VM_MOD_UI:
		arr = vmExports_ui;
		n = sizeof( vmExports_ui ) / sizeof( vmExports_ui[0] );
		break;
	default:
		return MAX_VMMAIN_ARGS - 1;
	}

	for ( i = 0; i < n; i++ ) {
		if ( arr[i].id == callnum ) {
			return arr[i].nargs;
		}
	}
	return MAX_VMMAIN_ARGS - 1;
}

static vmRecState_t *VM_GetRec( vm_t *vm ) {
	int i;
	for ( i = 0; i < MAX_REC_VMS; i++ ) {
		if ( recStates[i].vm == vm ) {
			return &recStates[i];
		}
	}
	return NULL;
}

static vmRecState_t *VM_AllocRec( vm_t *vm ) {
	vmRecState_t *r = VM_GetRec( vm );
	int i;
	if ( r ) {
		return r;
	}
	for ( i = 0; i < MAX_REC_VMS; i++ ) {
		if ( recStates[i].vm == NULL ) {
			Com_Memset( &recStates[i], 0, sizeof( recStates[i] ) );
			recStates[i].vm = vm;
			recStates[i].modKind = VM_ModKindFromName( vm->name );
			return &recStates[i];
		}
	}
	return NULL;
}

/* -------------------------------------------------------------------------
 * Fast 64-bit guest memory hashing (splitmix/xxhash-style mixing)
 * ------------------------------------------------------------------------- */

static ID_INLINE uint64_t HashMix64( uint64_t h, uint64_t x ) {
	h ^= x;
	h *= 0xbf58476d1ce4e5b9ULL;
	h ^= h >> 31;
	return h;
}

static uint64_t HashSlice64( uint64_t h, const byte *base, uint32_t start, uint32_t end ) {
	uint32_t pos = start;
	h = HashMix64( h, ( (uint64_t)start << 32 ) | (uint64_t)( end - start ) );

	/* Align to 8 bytes if needed */
	while ( pos < end && ( pos & 7 ) ) {
		h = HashMix64( h, (uint64_t)base[pos] | ( (uint64_t)pos << 8 ) );
		pos++;
	}
	/* Bulk 8-byte chunks */
	while ( pos + 8 <= end ) {
		uint64_t w;
		memcpy( &w, base + pos, 8 );
		h = HashMix64( h, w );
		pos += 8;
	}
	/* Tail bytes */
	while ( pos < end ) {
		h = HashMix64( h, (uint64_t)base[pos] | ( (uint64_t)pos << 8 ) );
		pos++;
	}
	return h;
}

static uint64_t VM_HashFull( const byte *base, uint32_t dataSize ) {
	return HashSlice64( 0x9e3779b97f4a7c15ULL, base, 0, dataSize );
}

/* Sort and merge ranges[0..n) in-place into disjoint ascending intervals. */
static int NormalizeRanges( vmRange_t *ranges, int n ) {
	int i, j, out;
	if ( n <= 1 ) {
		return n;
	}
	for ( i = 1; i < n; i++ ) {
		vmRange_t key = ranges[i];
		j = i - 1;
		while ( j >= 0 && ranges[j].start > key.start ) {
			ranges[j + 1] = ranges[j];
			j--;
		}
		ranges[j + 1] = key;
	}
	out = 0;
	for ( i = 0; i < n; i++ ) {
		if ( out > 0 && ranges[i].start <= ranges[out - 1].end ) {
			if ( ranges[i].end > ranges[out - 1].end ) {
				ranges[out - 1].end = ranges[i].end;
			}
		} else {
			ranges[out++] = ranges[i];
		}
	}
	return out;
}

/* Hash all bytes in [0, dataSize) EXCEPT those in sorted disjoint ranges[]. */
static uint64_t VM_HashExcluding( const byte *base, uint32_t dataSize,
                                  const vmRange_t *ranges, int nranges ) {
	uint64_t h = 0x9e3779b97f4a7c15ULL;
	uint32_t cursor = 0;
	int i;

	for ( i = 0; i < nranges; i++ ) {
		if ( ranges[i].start > cursor ) {
			h = HashSlice64( h, base, cursor, ranges[i].start );
		}
		if ( ranges[i].end > cursor ) {
			cursor = ranges[i].end;
		}
	}
	if ( cursor < dataSize ) {
		h = HashSlice64( h, base, cursor, dataSize );
	}
	return h;
}

/* -------------------------------------------------------------------------
 * File I/O and hex/JSONL emission
 * ------------------------------------------------------------------------- */

static void EnsureTranscriptOpen( void ) {
	if ( transcriptFp || transcriptClosed ) {
		return;
	}
	transcriptFp = fopen( outputPath, "wb" );
	if ( !transcriptFp ) {
		Com_Printf( "HARNESS_TRANSCRIPT_ERROR failed to open %s\n", outputPath );
		transcriptClosed = qtrue;
		return;
	}
	setvbuf( transcriptFp, transcriptIoBuf, _IOFBF, sizeof( transcriptIoBuf ) );
	fprintf( transcriptFp,
		"{\"t\":\"meta\",\"vm\":\"%s\",\"debug\":%d,\"vclock\":%d,\"faultTrap\":%d}\n",
		targetVmName, debugMode, vclockStepMs, faultTrapId );
}

static void WriteHexBytes( FILE *fp, const byte *data, uint32_t len ) {
	static const char hex[] = "0123456789abcdef";
	char buf[512];
	uint32_t i = 0;

	while ( i < len ) {
		uint32_t chunk = len - i;
		uint32_t j;
		if ( chunk > 256 ) {
			chunk = 256;
		}
		for ( j = 0; j < chunk; j++ ) {
			byte b = data[i + j];
			buf[j * 2] = hex[b >> 4];
			buf[j * 2 + 1] = hex[b & 0x0f];
		}
		fwrite( buf, 1, chunk * 2, fp );
		i += chunk;
	}
}

/* Emit changed byte spans comparing cur vs prev within [start, end).
 * Returns number of spans emitted. */
static int EmitDiffRange( FILE *fp, const byte *cur, const byte *prev,
                          uint32_t start, uint32_t end, int *needComma,
                          uint64_t *spanCounter ) {
	uint32_t pos = start;
	int emitted = 0;

	while ( pos < end ) {
		/* Fast 8-byte skip while identical */
		while ( pos + 8 <= end ) {
			uint64_t a, b;
			memcpy( &a, cur + pos, 8 );
			memcpy( &b, prev + pos, 8 );
			if ( a != b ) {
				break;
			}
			pos += 8;
		}
		while ( pos < end && cur[pos] == prev[pos] ) {
			pos++;
		}
		if ( pos >= end ) {
			break;
		}
		{
			uint32_t spanStart = pos;
			while ( pos < end && cur[pos] != prev[pos] ) {
				pos++;
			}
			/* Coalesce tiny 1-2 byte equal gaps inside a struct write */
			while ( pos + 2 < end && cur[pos] == prev[pos] &&
			        ( cur[pos + 1] != prev[pos + 1] || cur[pos + 2] != prev[pos + 2] ) ) {
				pos++;
				while ( pos < end && cur[pos] != prev[pos] ) {
					pos++;
				}
			}
			if ( fp ) {
				if ( *needComma ) {
					fputc( ',', fp );
				}
				fprintf( fp, "[%u,\"", spanStart );
				WriteHexBytes( fp, cur + spanStart, pos - spanStart );
				fputs( "\"]", fp );
				*needComma = 1;
			}
			emitted++;
			if ( spanCounter ) {
				(*spanCounter)++;
			}
		}
	}
	return emitted;
}

/* -------------------------------------------------------------------------
 * Predicted write range computation from the canonical trap table
 * ------------------------------------------------------------------------- */

static void AddRange( vmTrapFrame_t *f, uint32_t dataMask, uint32_t dataSize,
                      uint32_t rawAddr, int32_t len ) {
	uint32_t addr, end;
	if ( rawAddr == 0 || len <= 0 || f->nranges >= MAX_RANGES ) {
		return;
	}
	addr = rawAddr & dataMask;
	if ( (uint32_t)len > dataSize - addr ) {
		end = dataSize;
	} else {
		end = addr + (uint32_t)len;
	}
	if ( end <= addr ) {
		return;
	}
	f->ranges[f->nranges].start = addr;
	f->ranges[f->nranges].end = end;
	f->nranges++;
}

static void ComputePredictedWriteRanges( vmRecState_t *rec, vm_t *vm,
                                         vmTrapFrame_t *f, const intptr_t *args ) {
	const vmTrapSig_t *sig = f->sig;
	uint32_t dataMask = vm->dataMask;
	uint32_t dataSize = rec->dataSize;
	int i;

	f->nranges = 0;
	if ( !sig ) {
		return;
	}
	if ( faultTrapId >= 0 && f->trapNum == faultTrapId ) {
		/* Deliberate fault injection for negative self-testing of debug verifier. */
		return;
	}

	for ( i = 0; i < sig->nwrites; i++ ) {
		const vmTrapWriteSpec_t *ws = &sig->writes[i];
		int32_t rawAddr = (int32_t)args[ws->argIndex];
		int32_t len = 0;

		if ( rawAddr == 0 ) {
			continue;
		}
		switch ( ws->sizeKind ) {
		case VM_WSIZE_CONST:
			len = ws->elemBytes;
			break;
		case VM_WSIZE_ARG:
			len = (int32_t)args[ws->sizeArg];
			break;
		case VM_WSIZE_ARG_ELEM:
			len = (int32_t)args[ws->sizeArg] * ws->elemBytes;
			break;
		case VM_WSIZE_CSTR:
			len = ws->elemBytes;
			break;
		default:
			len = 0;
			break;
		}
		if ( ( sig->excFlags & VM_TRAP_EXC_UI_CDKEY ) && len < 17 ) {
			len = 17;
		}
		AddRange( f, dataMask, dataSize, (uint32_t)rawAddr, len );
	}

	/* Explicit exception: G_BOT_FREE_CLIENT clears SVF_BOT in
	 * gentities[clientNum].r.svFlags via G_LOCATE_GAME_DATA. */
	if ( ( sig->excFlags & VM_TRAP_EXC_BOT_FREE ) && rec->hasLocateData ) {
		int32_t cli = (int32_t)args[1];
		if ( cli >= 0 && cli < MAX_CLIENTS && rec->locateEntSize >= sizeof( sharedEntity_t ) ) {
			uint32_t off = rec->locateEntBase + (uint32_t)cli * rec->locateEntSize +
			               (uint32_t)offsetof( sharedEntity_t, r.svFlags );
			AddRange( f, dataMask, dataSize, off, (int32_t)sizeof( int ) );
		}
	}

	/* Explicit exception: G_BOT_ALLOCATE_CLIENT writes gentities[ret].s.number = ret
	 * via G_LOCATE_GAME_DATA; pre-save s.number across client slots so non-debug
	 * recording can diff exact changed bytes once ret is known. */
	if ( ( sig->excFlags & VM_TRAP_EXC_BOT_ALLOC ) && rec->hasLocateData ) {
		if ( rec->locateEntSize >= sizeof( sharedEntity_t ) ) {
			uint32_t span = MAX_CLIENTS * rec->locateEntSize;
			AddRange( f, dataMask, dataSize, rec->locateEntBase, (int32_t)span );
		}
	}

	/* Explicit exception: UI_CMD_EXECUTETEXT in 32-bit Wasm rewrites args[1]
	 * in place on guest stack when EXEC_NOW is given snd_restart/vid_restart/quit. */
	if ( ( sig->excFlags & VM_TRAP_EXC_UI_CMD_REWRITE ) && sizeof( intptr_t ) == sizeof( int ) ) {
		if ( args[1] == EXEC_NOW && args[2] != 0 ) {
			const char *cmd = (const char *)( vm->dataBase + ( (uint32_t)args[2] & dataMask ) );
			if ( !strncmp( cmd, "snd_restart", 11 ) ||
			     !strncmp( cmd, "vid_restart", 11 ) ||
			     !strncmp( cmd, "quit", 5 ) ) {
				const byte *p = (const byte *)&args[1];
				if ( p >= vm->dataBase && p + 4 <= vm->dataBase + dataSize ) {
					AddRange( f, dataMask, dataSize, (uint32_t)( p - vm->dataBase ), 4 );
				}
			}
		}
	}

	f->nranges = NormalizeRanges( f->ranges, f->nranges );
}

static void SavePreRanges( vmTrapFrame_t *f, const byte *base ) {
	size_t total = 0;
	int i;
	for ( i = 0; i < f->nranges; i++ ) {
		total += (size_t)( f->ranges[i].end - f->ranges[i].start );
	}
	f->preBufLen = total;
	if ( total == 0 ) {
		return;
	}
	if ( total > f->preBufCap ) {
		byte *nb = (byte *)realloc( f->preBuf, total );
		if ( !nb ) {
			Com_Error( ERR_FATAL, "VM_Transcript: out of memory saving pre-trap ranges" );
		}
		f->preBuf = nb;
		f->preBufCap = total;
	}
	total = 0;
	for ( i = 0; i < f->nranges; i++ ) {
		size_t n = (size_t)( f->ranges[i].end - f->ranges[i].start );
		memcpy( f->preBuf + total, base + f->ranges[i].start, n );
		total += n;
	}
}

static void SaveDebugSnap( vmTrapFrame_t *f, const byte *base, uint32_t dataSize ) {
	if ( !debugMode ) {
		return;
	}
	if ( dataSize > f->debugSnapCap ) {
		byte *nb = (byte *)realloc( f->debugSnap, dataSize );
		if ( !nb ) {
			Com_Error( ERR_FATAL, "VM_Transcript: out of memory allocating debugSnap" );
		}
		f->debugSnap = nb;
		f->debugSnapCap = dataSize;
	}
	memcpy( f->debugSnap, base, dataSize );
	f->preHash = VM_HashExcluding( base, dataSize, f->ranges, f->nranges );
}

/* Check for any unpredicted guest memory writes in [0, dataSize) outside f->ranges. */
static void VerifyNoUnpredictedTrapWrites( vmRecState_t *rec, vm_t *vm,
                                           vmTrapFrame_t *f, int depth ) {
	uint64_t postHash;
	uint32_t cursor = 0;
	int i;

	if ( !debugMode || !f->debugSnap ) {
		return;
	}
	postHash = VM_HashExcluding( vm->dataBase, rec->dataSize, f->ranges, f->nranges );
	if ( postHash == f->preHash ) {
		return;
	}

	/* Hash mismatch: locate every unpredicted changed byte span! */
	for ( i = 0; i <= f->nranges; i++ ) {
		uint32_t segStart = cursor;
		uint32_t segEnd = ( i < f->nranges ) ? f->ranges[i].start : rec->dataSize;
		uint32_t pos = segStart;

		while ( pos < segEnd ) {
			while ( pos < segEnd && vm->dataBase[pos] == f->debugSnap[pos] ) {
				pos++;
			}
			if ( pos >= segEnd ) {
				break;
			}
			{
				uint32_t spanStart = pos;
				while ( pos < segEnd && vm->dataBase[pos] != f->debugSnap[pos] ) {
					pos++;
				}
				rec->unpredictedWrites++;
				Com_Printf(
					"HARNESS_TRANSCRIPT_UNPREDICTED vm=%s trap=%d(%s) d=%d off=0x%x len=%u pre=%016llx post=%016llx\n",
					VM_ModKindName( rec->modKind ),
					f->trapNum,
					f->sig ? f->sig->name : "UNKNOWN",
					depth,
					spanStart,
					pos - spanStart,
					(unsigned long long)f->preHash,
					(unsigned long long)postHash );
				if ( transcriptFp ) {
					fprintf( transcriptFp,
						"{\"t\":\"unpredicted\",\"d\":%d,\"id\":%d,\"name\":\"%s\",\"off\":%u,\"len\":%u}\n",
						depth, f->trapNum, f->sig ? f->sig->name : "UNKNOWN",
						spanStart, pos - spanStart );
				}
			}
		}
		if ( i < f->nranges ) {
			cursor = f->ranges[i].end;
		}
	}
}

static qboolean InLocateRegions( const vmRecState_t *rec, uint32_t start, uint32_t end ) {
	if ( !rec->hasLocateData ) {
		return qfalse;
	}
	if ( rec->locateEntBase && rec->locateEntSize > 0 ) {
		uint32_t n = rec->locateNumEnts > MAX_CLIENTS ? rec->locateNumEnts : MAX_CLIENTS;
		uint32_t entEnd = rec->locateEntBase + n * rec->locateEntSize;
		if ( start >= rec->locateEntBase && end <= entEnd ) {
			return qtrue;
		}
	}
	if ( rec->locateCliBase && rec->locateCliSize > 0 ) {
		uint32_t cliEnd = rec->locateCliBase + MAX_CLIENTS * rec->locateCliSize;
		if ( start >= rec->locateCliBase && end <= cliEnd ) {
			return qtrue;
		}
	}
	return qfalse;
}

static qboolean HasChangesInRanges( const byte *cur, const vmTrapFrame_t *f ) {
	size_t off = 0;
	int i;
	for ( i = 0; i < f->nranges; i++ ) {
		size_t n = (size_t)( f->ranges[i].end - f->ranges[i].start );
		if ( memcmp( cur + f->ranges[i].start, f->preBuf + off, n ) != 0 ) {
			return qtrue;
		}
		off += n;
	}
	return qfalse;
}

static void EmitPredictedDiffs( FILE *fp, const byte *cur, const vmTrapFrame_t *f,
                                uint64_t *spanCounter ) {
	size_t off = 0;
	int i, needComma = 0;
	fputs( ",\"w\":[", fp );
	for ( i = 0; i < f->nranges; i++ ) {
		uint32_t start = f->ranges[i].start;
		uint32_t end = f->ranges[i].end;
		uint32_t n = end - start;
		/* Compare cur[start..end) vs f->preBuf[off..off+n) */
		uint32_t pos = 0;
		while ( pos < n ) {
			while ( pos < n && cur[start + pos] == f->preBuf[off + pos] ) {
				pos++;
			}
			if ( pos >= n ) {
				break;
			}
			{
				uint32_t s = pos;
				while ( pos < n && cur[start + pos] != f->preBuf[off + pos] ) {
					pos++;
				}
				while ( pos + 2 < n && cur[start + pos] == f->preBuf[off + pos] &&
				        ( cur[start + pos + 1] != f->preBuf[off + pos + 1] ||
				          cur[start + pos + 2] != f->preBuf[off + pos + 2] ) ) {
					pos++;
					while ( pos < n && cur[start + pos] != f->preBuf[off + pos] ) {
						pos++;
					}
				}
				if ( needComma ) {
					fputc( ',', fp );
				}
				fprintf( fp, "[%u,\"", start + s );
				WriteHexBytes( fp, cur + start + s, pos - s );
				fputs( "\"]", fp );
				needComma = 1;
				if ( spanCounter ) {
					(*spanCounter)++;
				}
			}
		}
		off += n;
	}
	fputc( ']', fp );
}

/* -------------------------------------------------------------------------
 * Public hooks
 * ------------------------------------------------------------------------- */

void VM_Transcript_OnLoad( vm_t *vm, qboolean isRestart ) {
	vmRecState_t *rec;
	uint32_t dataSize;
	uint64_t h;

	if ( !VM_ShouldRecord( vm ) ) {
		return;
	}
	EnsureTranscriptOpen();
	if ( !transcriptFp ) {
		return;
	}
	rec = VM_AllocRec( vm );
	if ( !rec ) {
		return;
	}

	dataSize = (uint32_t)( vm->dataMask + 1 );
	if ( rec->dataSize != dataSize || !rec->afterCallShadow ) {
		byte *nb = (byte *)realloc( rec->afterCallShadow, dataSize );
		if ( !nb ) {
			Com_Error( ERR_FATAL, "VM_Transcript: out of memory for shadow" );
		}
		rec->afterCallShadow = nb;
		rec->dataSize = dataSize;
	}
	memcpy( rec->afterCallShadow, vm->dataBase, dataSize );
	rec->hasAfterCallShadow = qtrue;
	rec->trapDepth = 0;
	rec->hasLocateData = qfalse;

	h = VM_HashFull( vm->dataBase, dataSize );
	fprintf( transcriptFp,
		"{\"t\":\"load\",\"vm\":\"%s\",\"restart\":%d,\"dataSize\":%u,\"codeLen\":%d,\"stack\":%d,\"memHash\":\"%016llx\"}\n",
		vm->name, isRestart ? 1 : 0, dataSize, vm->codeLength, vm->programStack,
		(unsigned long long)h );
}

void VM_Transcript_OnFree( vm_t *vm ) {
	vmRecState_t *rec = VM_GetRec( vm );
	int i;
	if ( !rec ) {
		return;
	}
	if ( transcriptFp && !transcriptClosed ) {
		fprintf( transcriptFp, "{\"t\":\"free\",\"vm\":\"%s\"}\n",
			VM_ModKindName( rec->modKind ) );
	}
	free( rec->afterCallShadow );
	for ( i = 0; i < MAX_TRAP_NEST; i++ ) {
		free( rec->trapStack[i].preBuf );
		free( rec->trapStack[i].debugSnap );
	}
	Com_Memset( rec, 0, sizeof( *rec ) );
}

void VM_Transcript_BeforeCall( vm_t *vm, int callnum, const int *args, int arity ) {
	vmRecState_t *rec = VM_GetRec( vm );
	int depth, i;

	if ( !rec || transcriptClosed || !transcriptFp ) {
		return;
	}
	depth = vm->callLevel - 1;
	if ( depth < 0 ) {
		depth = 0;
	}

	/* Recover cleanly if a prior trap exited via Com_Error longjmp. */
	if ( depth == 0 && rec->trapDepth > 0 ) {
		rec->trapDepth = 0;
	}

	if ( rec->trapDepth > 0 ) {
		/* Reentrant VM_Call inside an active trap on the same VM! */
		int td = rec->trapDepth - 1;
		vmTrapFrame_t *f = &rec->trapStack[td];
		VerifyNoUnpredictedTrapWrites( rec, vm, f, td );
		if ( !f->flushedCall ) {
			fprintf( transcriptFp, "{\"t\":\"trap_call\",\"d\":%d,\"id\":%d,\"args\":[",
				td, f->trapNum );
			for ( i = 0; i < f->nargs; i++ ) {
				if ( i ) fputc( ',', transcriptFp );
				fprintf( transcriptFp, "%d", (int)f->args[i] );
			}
			fputc( ']', transcriptFp );
			if ( HasChangesInRanges( vm->dataBase, f ) ) {
				EmitPredictedDiffs( transcriptFp, vm->dataBase, f, &rec->trapWriteSpans );
			}
			fputs( "}\n", transcriptFp );
			f->flushedCall = qtrue;
			rec->reentrantTraps++;
		}
	} else if ( rec->hasAfterCallShadow ) {
		/* Top-level VM_Call: record EVERY guest memory write by C host between calls! */
		if ( memcmp( vm->dataBase, rec->afterCallShadow, rec->dataSize ) != 0 ) {
			int needComma = 0;
			uint32_t pos = 0;
			fputs( "{\"t\":\"host_write\",\"w\":[", transcriptFp );
			EmitDiffRange( transcriptFp, vm->dataBase, rec->afterCallShadow,
				0, rec->dataSize, &needComma, &rec->betweenWriteSpans );
			fputs( "]}\n", transcriptFp );

			/* In debug mode, verify every between-call write is in G_LOCATE_GAME_DATA regions. */
			if ( debugMode ) {
				while ( pos < rec->dataSize ) {
					while ( pos < rec->dataSize &&
					        vm->dataBase[pos] == rec->afterCallShadow[pos] ) {
						pos++;
					}
					if ( pos >= rec->dataSize ) {
						break;
					}
					{
						uint32_t s = pos;
						while ( pos < rec->dataSize &&
						        vm->dataBase[pos] != rec->afterCallShadow[pos] ) {
							pos++;
						}
						if ( !InLocateRegions( rec, s, pos ) ) {
							rec->unpredictedWrites++;
							Com_Printf(
								"HARNESS_TRANSCRIPT_UNPREDICTED vm=%s between_calls off=0x%x len=%u\n",
								VM_ModKindName( rec->modKind ), s, pos - s );
							fprintf( transcriptFp,
								"{\"t\":\"unpredicted\",\"d\":0,\"id\":-1,\"name\":\"BETWEEN_CALLS\",\"off\":%u,\"len\":%u}\n",
								s, pos - s );
						}
					}
				}
			}
		}
	}

	rec->enters++;
	fprintf( transcriptFp, "{\"t\":\"enter\",\"d\":%d,\"call\":%d,\"args\":[", depth, callnum );
	for ( i = 0; i < arity; i++ ) {
		if ( i ) fputc( ',', transcriptFp );
		fprintf( transcriptFp, "%d", args[i] );
	}
	fputs( "]}\n", transcriptFp );
}

void VM_Transcript_AfterCall( vm_t *vm, int callnum, intptr_t retVal ) {
	vmRecState_t *rec = VM_GetRec( vm );
	int depth;
	(void)callnum;

	if ( !rec || transcriptClosed || !transcriptFp ) {
		return;
	}
	depth = vm->callLevel - 1;
	if ( depth < 0 ) {
		depth = 0;
	}
	fprintf( transcriptFp, "{\"t\":\"ret\",\"d\":%d,\"val\":%d}\n", depth, (int)retVal );

	if ( rec->trapDepth > 0 ) {
		/* Returning to an enclosing C trap: refresh its pre-state snapshot so
		 * post-reentry C writes are verified cleanly against guest's new memory. */
		vmTrapFrame_t *f = &rec->trapStack[rec->trapDepth - 1];
		SavePreRanges( f, vm->dataBase );
		SaveDebugSnap( f, vm->dataBase, rec->dataSize );
	} else {
		memcpy( rec->afterCallShadow, vm->dataBase, rec->dataSize );
		rec->hasAfterCallShadow = qtrue;
	}
}

void VM_Transcript_BeforeTrap( vm_t *vm, const intptr_t *args ) {
	vmRecState_t *rec = VM_GetRec( vm );
	vmTrapFrame_t *f;
	int i;

	if ( !rec || transcriptClosed || !transcriptFp ) {
		return;
	}
	if ( rec->trapDepth >= MAX_TRAP_NEST ) {
		Com_Error( ERR_FATAL, "VM_Transcript: trap nesting overflow" );
	}

	f = &rec->trapStack[rec->trapDepth++];
	f->trapNum = (int)args[0];
	f->sig = VM_FindTrapSig( rec->modKind, f->trapNum );
	f->nargs = f->sig ? f->sig->nargs : 0;
	for ( i = 0; i < f->nargs; i++ ) {
		f->args[i] = (int32_t)args[i + 1];
	}
	f->flushedCall = qfalse;

	/* Track G_LOCATE_GAME_DATA shared regions for between-call write verification. */
	if ( f->sig && ( f->sig->excFlags & VM_TRAP_EXC_LOCATE_GAME_DATA ) ) {
		rec->hasLocateData = qtrue;
		rec->locateEntBase = (uint32_t)args[1] & vm->dataMask;
		rec->locateNumEnts = (uint32_t)args[2];
		rec->locateEntSize = (uint32_t)args[3];
		rec->locateCliBase = (uint32_t)args[4] & vm->dataMask;
		rec->locateCliSize = (uint32_t)args[5];
	}

	ComputePredictedWriteRanges( rec, vm, f, args );
	SavePreRanges( f, vm->dataBase );
	SaveDebugSnap( f, vm->dataBase, rec->dataSize );
}

void VM_Transcript_AfterTrap( vm_t *vm, const intptr_t *args, intptr_t retVal ) {
	vmRecState_t *rec = VM_GetRec( vm );
	vmTrapFrame_t *f;
	int td, i;
	(void)args;

	if ( !rec || transcriptClosed || !transcriptFp || rec->trapDepth <= 0 ) {
		return;
	}

	td = --rec->trapDepth;
	f = &rec->trapStack[td];
	rec->traps++;

	/* Tighten G_BOT_ALLOCATE_CLIENT predicted range to the exact allocated slot's
	 * s.number (4 bytes) in debug mode, verifying all other bytes are untouched. */
	if ( debugMode && f->sig && ( f->sig->excFlags & VM_TRAP_EXC_BOT_ALLOC ) &&
	     rec->hasLocateData && f->debugSnap &&
	     !( faultTrapId >= 0 && f->trapNum == faultTrapId ) ) {
		vmRange_t exact[1];
		int nexact = 0;
		if ( retVal >= 0 && retVal < MAX_CLIENTS ) {
			uint32_t addr = ( rec->locateEntBase + (uint32_t)retVal * rec->locateEntSize ) & vm->dataMask;
			if ( addr + sizeof( int ) <= rec->dataSize ) {
				exact[0].start = addr;
				exact[0].end = addr + (uint32_t)sizeof( int );
				nexact = 1;
			}
		}
		f->preHash = VM_HashExcluding( f->debugSnap, rec->dataSize, exact, nexact );
		f->nranges = nexact;
		if ( nexact ) {
			f->ranges[0] = exact[0];
			SavePreRanges( f, f->debugSnap );
		} else {
			f->preBufLen = 0;
		}
	}

	VerifyNoUnpredictedTrapWrites( rec, vm, f, td );

	if ( f->flushedCall ) {
		fprintf( transcriptFp, "{\"t\":\"trap_ret\",\"d\":%d,\"id\":%d,\"ret\":%d",
			td, f->trapNum, (int)retVal );
		if ( HasChangesInRanges( vm->dataBase, f ) ) {
			EmitPredictedDiffs( transcriptFp, vm->dataBase, f, &rec->trapWriteSpans );
		}
		fputs( "}\n", transcriptFp );
	} else {
		fprintf( transcriptFp, "{\"t\":\"trap\",\"d\":%d,\"id\":%d,\"args\":[",
			td, f->trapNum );
		for ( i = 0; i < f->nargs; i++ ) {
			if ( i ) fputc( ',', transcriptFp );
			fprintf( transcriptFp, "%d", (int)f->args[i] );
		}
		fprintf( transcriptFp, "],\"ret\":%d", (int)retVal );
		if ( HasChangesInRanges( vm->dataBase, f ) ) {
			EmitPredictedDiffs( transcriptFp, vm->dataBase, f, &rec->trapWriteSpans );
		}
		fputs( "}\n", transcriptFp );
	}
}

/* -------------------------------------------------------------------------
 * Flush command & scripted UI input commands
 * ------------------------------------------------------------------------- */

static void VM_Transcript_Flush_f( void ) {
	int i;
	uint64_t enters = 0, traps = 0, tw = 0, bw = 0, reent = 0, unpred = 0;
	uint64_t finalHash = 0;

	for ( i = 0; i < MAX_REC_VMS; i++ ) {
		if ( recStates[i].vm ) {
			enters += recStates[i].enters;
			traps += recStates[i].traps;
			tw += recStates[i].trapWriteSpans;
			bw += recStates[i].betweenWriteSpans;
			reent += recStates[i].reentrantTraps;
			unpred += recStates[i].unpredictedWrites;
			if ( recStates[i].vm->dataBase && recStates[i].dataSize ) {
				finalHash = VM_HashFull( recStates[i].vm->dataBase, recStates[i].dataSize );
			}
		}
	}

	if ( transcriptFp && !transcriptClosed ) {
		fprintf( transcriptFp,
			"{\"t\":\"summary\",\"vm\":\"%s\",\"enters\":%llu,\"traps\":%llu,"
			"\"trapWrites\":%llu,\"betweenWrites\":%llu,\"reentrant\":%llu,"
			"\"unpredicted\":%llu,\"memHash\":\"%016llx\"}\n",
			targetVmName,
			(unsigned long long)enters,
			(unsigned long long)traps,
			(unsigned long long)tw,
			(unsigned long long)bw,
			(unsigned long long)reent,
			(unsigned long long)unpred,
			(unsigned long long)finalHash );
		fflush( transcriptFp );
		fclose( transcriptFp );
		transcriptFp = NULL;
		transcriptClosed = qtrue;
	}

	Com_Printf(
		"HARNESS_TRANSCRIPT_DONE vm=%s enters=%llu traps=%llu trap_writes=%llu "
		"between_writes=%llu reentrant=%llu unpredicted=%llu memHash=%016llx path=%s\n",
		targetVmName,
		(unsigned long long)enters,
		(unsigned long long)traps,
		(unsigned long long)tw,
		(unsigned long long)bw,
		(unsigned long long)reent,
		(unsigned long long)unpred,
		(unsigned long long)finalHash,
		outputPath );
}

#ifndef DEDICATED
static void Harness_Key_f( void ) {
	int key;
	if ( Cmd_Argc() < 2 ) {
		return;
	}
	key = atoi( Cmd_Argv( 1 ) );
	if ( Cmd_Argc() >= 3 ) {
		CL_KeyEvent( key, atoi( Cmd_Argv( 2 ) ) != 0, (unsigned)Sys_Milliseconds() );
	} else {
		CL_KeyEvent( key, qtrue, (unsigned)Sys_Milliseconds() );
		CL_KeyEvent( key, qfalse, (unsigned)Sys_Milliseconds() );
	}
}

static void Harness_Mouse_f( void ) {
	if ( Cmd_Argc() < 3 ) {
		return;
	}
	CL_MouseEvent( atoi( Cmd_Argv( 1 ) ), atoi( Cmd_Argv( 2 ) ), Sys_Milliseconds() );
}

static void Harness_Char_f( void ) {
	if ( Cmd_Argc() < 2 ) {
		return;
	}
	CL_CharEvent( atoi( Cmd_Argv( 1 ) ) );
}
#endif

/* -------------------------------------------------------------------------
 * Initialization & virtual clock accessors
 * ------------------------------------------------------------------------- */

void VM_Transcript_Init( void ) {
	const char *vmOpt = Cvar_VariableString( "harness_transcript" );
	const char *outOpt = Cvar_VariableString( "harness_transcript_out" );
	int vc = Cvar_VariableIntegerValue( "harness_transcript_vclock" );

	if ( vc > 0 ) {
		vclockStepMs = vc;
		vclockMs = 1000;
	}

	if ( !vmOpt || !vmOpt[0] ) {
		vmTranscriptActive = 0;
		return;
	}

	Q_strncpyz( targetVmName, vmOpt, sizeof( targetVmName ) );
	if ( outOpt && outOpt[0] ) {
		Q_strncpyz( outputPath, outOpt, sizeof( outputPath ) );
	} else {
		Q_strncpyz( outputPath, "/transcript.jsonl", sizeof( outputPath ) );
	}
	debugMode = Cvar_VariableIntegerValue( "harness_transcript_debug" ) != 0;
	if ( Cvar_VariableString( "harness_transcript_fault_trap" )[0] ) {
		faultTrapId = Cvar_VariableIntegerValue( "harness_transcript_fault_trap" );
	} else {
		faultTrapId = -1;
	}
	transcriptClosed = qfalse;
	vmTranscriptActive = 1;
	Com_Printf( "harness: transcript enabled vm=%s debug=%d vclock=%d out=%s\n",
		targetVmName, debugMode, vclockStepMs, outputPath );
}

void VM_Transcript_InitCommands( void ) {
	if ( !vmTranscriptActive ) {
		return;
	}
	Cmd_AddCommand( "harness_transcript_flush", VM_Transcript_Flush_f );
#ifndef DEDICATED
	Cmd_AddCommand( "harness_key", Harness_Key_f );
	Cmd_AddCommand( "harness_mouse", Harness_Mouse_f );
	Cmd_AddCommand( "harness_char", Harness_Char_f );
#endif
}

int VM_Transcript_VClockActive( void ) {
	return vclockStepMs > 0;
}

int VM_Transcript_VClockMs( void ) {
	return vclockMs;
}

void VM_Transcript_VClockTick( void ) {
	if ( vclockStepMs > 0 ) {
		vclockMs += vclockStepMs;
	}
}
