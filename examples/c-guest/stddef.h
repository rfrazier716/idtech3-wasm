/*
 * stddef.h shim for q3lcc: the generated shared_types.h includes
 * <stddef.h> for offsetof and uses _Static_assert/_Alignof, which
 * are host-compiler features q3lcc does not have. The layout
 * assertions already ran when the header was generated and in the
 * qvm-traps check (shared_types_assert.c on the host compiler), so
 * in a guest build they compile away. offsetof is the classic
 * null-pointer form; every QVM scalar is 4 bytes, so alignment is 4.
 */
#ifndef QVM_GUEST_STDDEF_SHIM_H
#define QVM_GUEST_STDDEF_SHIM_H

#define offsetof(type, member) ((int)&(((type *)0)->member))
#define _Static_assert(cond, msg)
#define _Alignof(type) 4

#endif
