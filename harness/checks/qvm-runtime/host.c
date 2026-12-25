/* Test host that links the C reference interpreter and the Rust runtime into
 * one module. `impl` selects: 0 = C (vm_interpreted.c), 1 = Rust (through
 * vm_rust.c), 2 = a stub that runs nothing, for the negative test. */
#include <emscripten.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include "qcommon/vm_local.h"
#include "qcommon/vm_rust.h"

int vmTranscriptActive = 0;
int vm_debugLevel;
vm_t *currentVM;
static vm_t vms[3];
static int forced_unload;
#define vmTable vms /* for VM_Forced_Unload_Done */
#define MAX_VM 3

/* Throwing from JS abandons all frames, as Com_Error's longjmp does. */
EM_JS( void, js_error, ( const char *message ), { Module.onError( UTF8ToString( message ) ); } )
EM_JS( int, js_trap, ( int impl, intptr_t *args ), { return Module.onTrap( impl, args >> 2 ); } )

void QDECL Com_Error( int level, const char *fmt, ... ) {
	char text[1024];
	va_list ap;
	va_start( ap, fmt );
	vsnprintf( text, sizeof( text ), fmt, ap );
	va_end( ap );
	js_error( text );
	abort();
}
void QDECL Com_Printf( const char *fmt, ... ) {}
/* Pending-error legs vm_rust.c raises through (M7.1b), semantics
 * copied from common.c: first pending error wins, raise clears
 * then Com_Errors. Without these the check host does not link. */
static int pending_active;
static int pending_code;
static char pending_message[1024];
void Com_SetPendingError( int code, const char *message ) {
	if ( !pending_active ) {
		pending_active = 1;
		pending_code = code;
		snprintf( pending_message, sizeof( pending_message ), "%s", message ? message : "" );
	}
}
qboolean Com_HasPendingError( void ) { return pending_active; }
void Com_RaisePendingError( void ) {
	if ( pending_active ) {
		int code = pending_code;
		char message[1024];
		snprintf( message, sizeof( message ), "%s", pending_message );
		pending_active = 0;
		Com_Error( code, "%s", message );
	}
}
void *Hunk_Alloc( int size, ha_pref preference ) { return calloc( size, 1 ); }
void VM_Debug( int level ) {}
const char *VM_ValueToSymbol( vm_t *vm, int value ) { return ""; }
void VM_Transcript_BeforeTrap( vm_t *vm, const intptr_t *args ) {}
void VM_Transcript_AfterTrap( vm_t *vm, const intptr_t *args, intptr_t ret ) {}

/* VM_BlockCopy, VM_Forced_Unload_Done and VM_HashFull, cut out by check.py */
#include "from_engine.inc"

static intptr_t Trap( intptr_t *args ) {
	vm_t *vm = currentVM;
	intptr_t r = js_trap( vm - vms, args );
	currentVM = vm;
	return r;
}

static void LoadData( vm_t *vm, const byte *file ) {
	const vmHeader_t *h = (const vmHeader_t *)file;
	memset( vm->dataBase, 0, vm->dataAlloc );
	memcpy( vm->dataBase, file + h->dataOffset, h->dataLength + h->litLength );
}

/* What Com_Error does for VMs that survive it; the engine's own function. */
EMSCRIPTEN_KEEPALIVE void h_after_error( void ) { VM_Forced_Unload_Done(); }

EMSCRIPTEN_KEEPALIVE int h_call_level( int impl ) { return vms[impl].callLevel; }

EMSCRIPTEN_KEEPALIVE byte *h_load( int impl, byte *file, int length, int restart ) {
	vmHeader_t *h = (vmHeader_t *)file;
	vm_t *vm = &vms[impl];
	int size = 1;

	if ( !restart ) {
		if ( vm->destroy ) {
			vm->destroy( vm );
		}
		free( vm->dataBase );
		free( vm->codeBase );
		free( vm->instructionPointers );
		memset( vm, 0, sizeof( *vm ) );
		while ( size < h->dataLength + h->litLength + h->bssLength ) {
			size <<= 1;
		}
		vm->dataAlloc = size + 4;
		vm->dataMask = size - 1;
		vm->dataBase = malloc( vm->dataAlloc );
		vm->systemCall = Trap;
		vm->fileLength = length;
		vm->codeLength = h->codeLength;
		vm->instructionCount = h->instructionCount;
		vm->instructionPointers = calloc( h->instructionCount, sizeof( intptr_t ) );
		LoadData( vm, file );
		vm->programStack = vm->dataMask + 1;
		if ( impl == 0 ) {
			VM_PrepareInterpreter( vm, h );
		} else {
			idt3_shim_vm_load( vm, h );
		}
	} else {
		LoadData( vm, file );
	}
	return vm->dataBase;
}

EMSCRIPTEN_KEEPALIVE int h_call( int impl, int *args ) {
	vm_t *vm = &vms[impl];
	int r;
	currentVM = vm;
	++vm->callLevel; /* as VM_Call does */
	r = impl == 0 ? VM_CallInterpreted( vm, args ) : impl == 1 ? idt3_shim_vm_call( vm, args ) : 0;
	--vm->callLevel;
	return r;
}

EMSCRIPTEN_KEEPALIVE int h_size( int impl ) { return vms[impl].dataMask + 1; }

EMSCRIPTEN_KEEPALIVE int h_same_memory( int a, int b ) {
	return vms[a].dataMask == vms[b].dataMask
		&& !memcmp( vms[a].dataBase, vms[b].dataBase, vms[a].dataMask + 1 );
}

EMSCRIPTEN_KEEPALIVE const char *h_hash( int impl ) {
	static char text[17];
	snprintf( text, sizeof( text ), "%016llx",
		(unsigned long long)VM_HashFull( vms[impl].dataBase, vms[impl].dataMask + 1 ) );
	return text;
}
