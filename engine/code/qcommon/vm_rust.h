/*
 * idtech3-wasm: the Rust QVM runtime (rust/qvm) as C sees it. The other side
 * is binder/src/guest.rs; keep the two in step.
 */
#ifndef VM_RUST_H
#define VM_RUST_H

#include "qcommon.h"

// One vmMain call in progress. Opaque, and owned by the C frame that makes
// the call: when Com_Error longjmps past that frame, the call is simply gone.
typedef struct {
	_Alignas( 8 ) uint32_t	opaque[264];
} idt3_vm_activation_t;

typedef struct {
	uint32_t	value;
	uint32_t	extra;
	/* idtech3-wasm: counted-mode deltas for this run segment
	 * (stress-rail S4 gated VM perf series); zero uncounted. */
	uint64_t	instructions;
	uint64_t	traps;
} idt3_vm_exit_t;

_Static_assert( sizeof( idt3_vm_activation_t ) == 1056, "Activation in binder/src/guest.rs" );
_Static_assert( sizeof( idt3_vm_exit_t ) == 24 && offsetof( idt3_vm_exit_t, extra ) == 4,
	"VmExit in binder/src/guest.rs" );

enum {
	IDT3_VM_TRAP,				// value: guest address of the arguments, extra: stack top
	IDT3_VM_RETURN,				// value: the result
	IDT3_VM_DIVIDE_BY_ZERO,		// value: opcode
	IDT3_VM_BAD_TARGET,			// value: opcode
	IDT3_VM_NOT_AN_INSTRUCTION,
	IDT3_VM_BLOCK_COPY,
	IDT3_VM_PROGRAM_STACK,
	IDT3_VM_UNBALANCED			// value: bottom operand, extra: height
};

void	*idt3_rs_vm_load( const byte *code, size_t length, uint32_t instructions,
			idt3_vm_exit_t *error );
void	idt3_rs_vm_free( void *program );
int		idt3_rs_vm_enter( idt3_vm_activation_t *activation, byte *data, size_t length,
			uint32_t stackTop, const int *args );
int		idt3_rs_vm_run( const void *program, idt3_vm_activation_t *activation, byte *data,
			size_t length, const int *answer, int counted, idt3_vm_exit_t *exit );

void	idt3_shim_vm_load( vm_t *vm, const vmHeader_t *header );
int		idt3_shim_vm_call( vm_t *vm, const int *args );

#endif
