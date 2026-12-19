/* idtech3-wasm: deterministic executed-instruction measurement.
 * Linked only into profile build (tools/build-profile.sh), which
 * compiles engine with -fprofile-instr-generate (LLVM PGO counters).
 * (-finstrument-functions was tried first: engine idled after init.)
 * harness_profile_dump() called from ledger state sample (weak stub
 * there; normal build has no dependency) at deterministic demo
 * frame. Walks __start___llvm_prf_data records in memory and prints
 * name-hash, entry counter, counter count and highest counter per
 * function. Parsing .profraw instead
 * hits a raw-profile version mismatch (runtime v10 vs tool v11),
 * so we dump the structs directly. Record layout as emitted by the
 * clang in emsdk 6.0.12 (wasm32, 56 B; the InstrProfData.inc bundled
 * with emscripten describes an older, shorter record):
 *   u64 NameRef@0 (MD5 of name, first 8 bytes), u64 FuncHash@8,
 *   i32 CounterPtrDelta@16 (from record address), four more
 *   pointer-sized fields, u32 NumCounters@36, value-site and bitmap
 *   counts, padding.
 * The stride depends on the compiler. A wrong one still gives
 * repeatable output, but for the wrong functions, so the dump reports
 * the section remainder and tools/profile.py checks the result.
 */
#include <stdio.h>
#include <stdint.h>
#include <string.h>

#define RECORD_SIZE 56

extern char __start___llvm_prf_data[];
extern char __stop___llvm_prf_data[];

void harness_profile_dump(int frame) {
    int printed = 0;
    char *p;
    printf("HARNESS_COUNTS_BEGIN frame=%d\n", frame);
    for (p = __start___llvm_prf_data; p + RECORD_SIZE <= __stop___llvm_prf_data;
         p += RECORD_SIZE) {
        uint64_t name_ref, entry = 0;
        uint32_t counter_delta, num_counters;
        memcpy(&name_ref, p, 8);
        memcpy(&counter_delta, p + 16, 4);
        memcpy(&num_counters, p + 36, 4);
        uint64_t peak = 0;
        if (counter_delta && num_counters) {
            const char *c = p + (int32_t)counter_delta;
            uint32_t i;
            memcpy(&entry, c, 8);
            /* Hottest region in the function. For an interpreter loop
             * this is the dispatch count (tools/profile.py). */
            for (i = 0; i < num_counters; i++) {
                uint64_t v;
                memcpy(&v, c + 8 * i, 8);
                if (v > peak)
                    peak = v;
            }
        }
        if (entry) {
            printf("HARNESS_COUNTS %016llx %llu %u %llu\n",
                   (unsigned long long)name_ref,
                   (unsigned long long)entry, num_counters,
                   (unsigned long long)peak);
            printed++;
        }
    }
    printf("HARNESS_COUNTS_END frame=%d functions=%d remainder=%d\n",
           frame, printed, (int)(__stop___llvm_prf_data - p));
    fflush(stdout);
}
