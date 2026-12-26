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

int idt3_shim_vm_call( vm_t *vm, const int *args ) {
	idt3_vm_activation_t activation;
	idt3_vm_exit_t exit = { 0, 0 };
	const int stackOnEntry = vm->programStack;
	const int *answer = NULL;
	int kind, result;

	kind = idt3_rs_vm_enter( &activation, vm->dataBase, vm->dataAlloc, stackOnEntry, args );
	if ( kind == IDT3_VM_TRAP ) {
		kind = idt3_rs_vm_run( vm->program, &activation, vm->dataBase, vm->dataAlloc, NULL, &exit );
	}

	while ( kind == IDT3_VM_TRAP ) {
		intptr_t *trap = (intptr_t *)( vm->dataBase + exit.value );

		// the trap may call into this VM again
		vm->programStack = exit.extra;
		if ( vmTranscriptActive ) {
			VM_Transcript_BeforeTrap( vm, trap );
			result = vm->systemCall( trap );
			VM_Transcript_AfterTrap( vm, trap, result );
		} else {
			result = vm->systemCall( trap );
		}
		/* M7.1b: trap handler set a pending Com_Error (CG_ERROR,
		 * bad trap, captured service trap). Raise before guest
		 * resumes; binder Rust frame has returned, so longjmp
		 * crosses only C VM shim frames. */
		Com_RaisePendingError();
		answer = &result;
		kind = idt3_rs_vm_run( vm->program, &activation, vm->dataBase, vm->dataAlloc, answer, &exit );
	}

	vm->programStack = stackOnEntry;
	if ( kind != IDT3_VM_RETURN ) {
		VM_Fault( kind, &exit );
	}
	return exit.value;
}
