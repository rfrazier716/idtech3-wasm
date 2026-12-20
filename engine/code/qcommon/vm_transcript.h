/*
 * idtech3-wasm: QVM trap transcript recorder and debug guest-memory hash verifier.
 *
 * Driven by engine/code/qcommon/vm_trap_table.h (generated from the canonical
 * table harness/oracles/qvm-traps/trap_signatures.json).
 *
 * Completely inactive unless +set harness_transcript <qagame|cgame|ui|all>
 * is passed on the command line.
 */
#ifndef VM_TRANSCRIPT_H
#define VM_TRANSCRIPT_H

#include "qcommon.h"

extern int vmTranscriptActive;

/* Init (called from common.c) */
void VM_Transcript_Init( void );
void VM_Transcript_InitCommands( void );

/* VM lifecycle & call hooks (called from vm.c / vm_interpreted.c when vmTranscriptActive) */
void VM_Transcript_OnLoad( vm_t *vm, qboolean isRestart );
void VM_Transcript_OnFree( vm_t *vm );
int  VM_Transcript_ExportArity( vm_t *vm, int callnum );
void VM_Transcript_BeforeCall( vm_t *vm, int callnum, const int *args, int arity );
void VM_Transcript_AfterCall( vm_t *vm, int callnum, intptr_t retVal );
void VM_Transcript_BeforeTrap( vm_t *vm, const intptr_t *args );
void VM_Transcript_AfterTrap( vm_t *vm, const intptr_t *args, intptr_t retVal );

#endif /* VM_TRANSCRIPT_H */
