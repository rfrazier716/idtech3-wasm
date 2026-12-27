/*
 * idtech3-wasm: runs guests on the Rust QVM runtime (rust/qvm). Replaces
 * vm_interpreted.c, which stays in the tree as the reference.
 *
 * Rust returns here for every trap and every fault, so no Rust frame is
 * live while a trap handler runs or Com_Error longjmps.
 */
#include "vm_local.h"
#include "vm_rust.h"
#include "vm_transcript.h"
#include <string.h>
#ifdef __EMSCRIPTEN__
#include <emscripten/emscripten.h>
#endif

// Trap handlers read their arguments in place, in guest memory.
_Static_assert( sizeof( intptr_t ) == sizeof( int ), "guest words are passed as intptr_t" );

static void VM_FreeProgram( vm_t *vm ) {
	if ( vm->program ) {
		idt3_rs_vm_free( vm->program );
		vm->program = NULL;
	}
}

void idt3_shim_vm_load( vm_t *vm, const vmHeader_t *header ) {
	static const char *const reasons[] = {
		"code is truncated", "unknown instruction", "jump to invalid instruction number"
	};
	idt3_vm_exit_t error;

	if ( header->codeOffset < 0 || header->codeOffset > vm->fileLength
		|| header->codeLength > vm->fileLength - header->codeOffset ) {
		Com_Error( ERR_DROP, "%s.qvm: code segment is outside the file", vm->name );
	}
	vm->program = idt3_rs_vm_load( (const byte *)header + header->codeOffset,
		header->codeLength, header->instructionCount, &error );
	if ( !vm->program ) {
		Com_Error( ERR_DROP, "%s.qvm: %s at instruction %u", vm->name,
			reasons[error.value], error.extra );
	}
	vm->destroy = VM_FreeProgram;
}

static void VM_Fault( int kind, const idt3_vm_exit_t *fault ) {
	switch ( kind ) {
	case IDT3_VM_DIVIDE_BY_ZERO:
		Com_Error( ERR_DROP, "VM division by zero in %s",
			fault->value == OP_DIVI ? "OP_DIVI" : fault->value == OP_DIVU ? "OP_DIVU" :
			fault->value == OP_MODI ? "OP_MODI" : "OP_MODU" );
	case IDT3_VM_BAD_TARGET:
		Com_Error( ERR_DROP, "VM program counter out of range in %s",
			fault->value == OP_CALL ? "OP_CALL" : fault->value == OP_JUMP ? "OP_JUMP" :
			"OP_LEAVE" );
	case IDT3_VM_BLOCK_COPY:
		Com_Error( ERR_DROP, "OP_BLOCK_COPY out of range!" );
	case IDT3_VM_PROGRAM_STACK:
		Com_Error( ERR_DROP, "VM program stack out of range" );
	case IDT3_VM_UNBALANCED:
		Com_Error( ERR_DROP, "Interpreter error: opStack[0] = %X, opStackOfs = %d",
			fault->value, (int)fault->extra );
	default:
		Com_Error( ERR_DROP, "VM pc out of range" );
	}
}

/* idtech3-wasm: gated VM perf series (stress-rail S4). Only
 * the cgame module is accumulated here; qagame runs in the
 * runtime host and reports through the binder callback, and
 * ui is excluded by design. Gate off: one cvar check per
 * activation, uncounted interpreter loop, no clock reads. */
static double VM_PerfNowMs( void ) {
	return idt3_c_vm_perf_now_us() / 1000.0;
}

int idt3_shim_vm_call( vm_t *vm, const int *args ) {
	idt3_vm_activation_t activation;
	idt3_vm_exit_t exit = { 0, 0, 0, 0 };
	const int stackOnEntry = vm->programStack;
	const int *answer = NULL;
	const int perf = vm_perfSeries && vm_perfSeries->integer
		&& !strcmp( vm->name, "cgame" );
	int kind, result;
	double segmentStart;

	kind = idt3_rs_vm_enter( &activation, vm->dataBase, vm->dataAlloc, stackOnEntry, args );
	if ( kind == IDT3_VM_TRAP ) {
		segmentStart = perf ? VM_PerfNowMs() : 0;
		kind = idt3_rs_vm_run( vm->program, &activation, vm->dataBase, vm->dataAlloc, NULL, perf, &exit );
		if ( perf ) {
			VM_PerfAddCgame( exit.instructions, exit.traps,
				VM_PerfNowMs() - segmentStart, 0 );
		}
	}

	while ( kind == IDT3_VM_TRAP ) {
		intptr_t *trap = (intptr_t *)( vm->dataBase + exit.value );
		double trapStart = perf ? VM_PerfNowMs() : 0;
		double accumulatedBefore = perf ? VM_PerfAccumulatedMs() : 0;

		// the trap may call into this VM again
		vm->programStack = exit.extra;
		if ( vmTranscriptActive ) {
			VM_Transcript_BeforeTrap( vm, trap );
			result = vm->systemCall( trap );
			VM_Transcript_AfterTrap( vm, trap, result );
		} else {
			result = vm->systemCall( trap );
		}
		if ( perf ) {
			/* A trap may re-enter cgame (SCR_UpdateScreen);
			 * net the nested activation's already-added
			 * guest+trap time out of this segment so bands
			 * do not double-count. */
			VM_PerfAddCgame( 0, 0, 0, VM_PerfNowMs() - trapStart
				- ( VM_PerfAccumulatedMs() - accumulatedBefore ) );
		}
		/* M7.1b: trap handler set a pending Com_Error (CG_ERROR,
		 * bad trap, captured service trap). Raise before guest
		 * resumes; binder Rust frame has returned, so longjmp
		 * crosses only C VM shim frames. */
		Com_RaisePendingError();
		answer = &result;
		segmentStart = perf ? VM_PerfNowMs() : 0;
		kind = idt3_rs_vm_run( vm->program, &activation, vm->dataBase, vm->dataAlloc, answer, perf, &exit );
		if ( perf ) {
			VM_PerfAddCgame( exit.instructions, exit.traps,
				VM_PerfNowMs() - segmentStart, 0 );
		}
	}

	vm->programStack = stackOnEntry;
	if ( kind != IDT3_VM_RETURN ) {
		VM_Fault( kind, &exit );
	}
	return exit.value;
}
