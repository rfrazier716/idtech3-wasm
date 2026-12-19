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
 * so we dump the structs directly. Record layout (wasm32, 48 B):
 *   u64 NameRef (MD5 of name, first 8 bytes), u64 FuncHash,
 *   i32 CounterPtrDelta (from record address), *BitmapPtr,
 *   *FunctionPointer, *Values, u32 pad, u32 NumCounters@36,
 *   u16 NumValueSites[]
 */
#include <stdio.h>
#include <stdint.h>
#include <string.h>

extern char __start___llvm_prf_data[];
extern char __stop___llvm_prf_data[];

void harness_profile_dump(int frame) {
    int printed = 0;
    char *p;
    printf("HARNESS_COUNTS_BEGIN frame=%d\n", frame);
    for (p = __start___llvm_prf_data; p + 48 <= __stop___llvm_prf_data;
         p += 48) {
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
    printf("HARNESS_COUNTS_END frame=%d functions=%d\n", frame, printed);
    fflush(stdout);
}
