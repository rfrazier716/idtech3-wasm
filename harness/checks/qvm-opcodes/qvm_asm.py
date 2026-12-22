"""Minimal pure-Python QVM (VM_MAGIC) bytecode assembler.

Constructs valid id Tech 3 .qvm binaries at runtime (no binary assets
committed to the repository). Emits raw QVM opcodes directly without a C
compiler so edge-case instructions (OP_CVFI, OP_DIVI/MODI/DIVU/MODU,
OP_LSH/RSHI/RSHU) are never constant-folded away.
"""
from __future__ import annotations

import struct

VM_MAGIC = 0x12721444

# Exact opcode_t numbering from engine/code/qcommon/vm_local.h.
OP_UNDEF = 0
OP_IGNORE = 1
OP_BREAK = 2
OP_ENTER = 3
OP_LEAVE = 4
OP_CALL = 5
OP_PUSH = 6
OP_POP = 7
OP_CONST = 8
OP_LOCAL = 9
OP_JUMP = 10
OP_EQ = 11
OP_NE = 12
OP_LTI = 13
OP_LEI = 14
OP_GTI = 15
OP_GEI = 16
OP_LTU = 17
OP_LEU = 18
OP_GTU = 19
OP_GEU = 20
OP_EQF = 21
OP_NEF = 22
OP_LTF = 23
OP_LEF = 24
OP_GTF = 25
OP_GEF = 26
OP_LOAD1 = 27
OP_LOAD2 = 28
OP_LOAD4 = 29
OP_STORE1 = 30
OP_STORE2 = 31
OP_STORE4 = 32
OP_ARG = 33
OP_BLOCK_COPY = 34
OP_SEX8 = 35
OP_SEX16 = 36
OP_NEGI = 37
OP_ADD = 38
OP_SUB = 39
OP_DIVI = 40
OP_DIVU = 41
OP_MODI = 42
OP_MODU = 43
OP_MULI = 44
OP_MULU = 45
OP_BAND = 46
OP_BOR = 47
OP_BXOR = 48
OP_BCOM = 49
OP_LSH = 50
OP_RSHI = 51
OP_RSHU = 52
OP_NEGF = 53
OP_ADDF = 54
OP_SUBF = 55
OP_DIVF = 56
OP_MULF = 57
OP_CVIF = 58
OP_CVFI = 59

OPCODE_NAMES = [
    "OP_UNDEF", "OP_IGNORE", "OP_BREAK", "OP_ENTER", "OP_LEAVE", "OP_CALL",
    "OP_PUSH", "OP_POP", "OP_CONST", "OP_LOCAL", "OP_JUMP",
    "OP_EQ", "OP_NE", "OP_LTI", "OP_LEI", "OP_GTI", "OP_GEI",
    "OP_LTU", "OP_LEU", "OP_GTU", "OP_GEU",
    "OP_EQF", "OP_NEF", "OP_LTF", "OP_LEF", "OP_GTF", "OP_GEF",
    "OP_LOAD1", "OP_LOAD2", "OP_LOAD4", "OP_STORE1", "OP_STORE2", "OP_STORE4",
    "OP_ARG", "OP_BLOCK_COPY", "OP_SEX8", "OP_SEX16",
    "OP_NEGI", "OP_ADD", "OP_SUB", "OP_DIVI", "OP_DIVU", "OP_MODI", "OP_MODU",
    "OP_MULI", "OP_MULU", "OP_BAND", "OP_BOR", "OP_BXOR", "OP_BCOM",
    "OP_LSH", "OP_RSHI", "OP_RSHU",
    "OP_NEGF", "OP_ADDF", "OP_SUBF", "OP_DIVF", "OP_MULF",
    "OP_CVIF", "OP_CVFI",
]

IMM4_OPS = {
    OP_ENTER, OP_LEAVE, OP_CONST, OP_LOCAL, OP_BLOCK_COPY,
    OP_EQ, OP_NE, OP_LTI, OP_LEI, OP_GTI, OP_GEI,
    OP_LTU, OP_LEU, OP_GTU, OP_GEU,
    OP_EQF, OP_NEF, OP_LTF, OP_LEF, OP_GTF, OP_GEF,
}


def i32(v: int) -> int:
    v &= 0xFFFFFFFF
    return v - 0x100000000 if v >= 0x80000000 else v


def u32(v: int) -> int:
    return v & 0xFFFFFFFF


def f32_bits(x: float) -> int:
    return struct.unpack("<I", struct.pack("<f", x))[0]


class QvmAsm:
    """Minimal assembler producing a single VM_MAGIC .qvm image."""

    def __init__(self, min_mem: int = 0x20000):
        self.min_mem = min_mem
        # Instructions: list of (op, imm_or_reloc)
        # imm_or_reloc is None | int | ("label", name) | ("lit", offset)
        self.insns: list[tuple[int, object]] = []
        self.labels: dict[str, int] = {}
        # Reserve [0..16) as NULL guard so VM_ArgPtr(addr) is never NULL.
        self.data = bytearray(16)
        self.lit = bytearray()
        self._lit_cache: dict[bytes, int] = {}

    def label(self, name: str) -> None:
        if name in self.labels:
            raise ValueError(f"duplicate label: {name}")
        self.labels[name] = len(self.insns)

    def alloc_data(self, nbytes: int) -> int:
        while len(self.data) % 4 != 0:
            self.data.append(0)
        addr = len(self.data)
        self.data.extend(b"\x00" * ((nbytes + 3) & ~3))
        return addr

    def alloc_i32(self, value: int = 0) -> int:
        while len(self.data) % 4 != 0:
            self.data.append(0)
        addr = len(self.data)
        self.data.extend(struct.pack("<i", i32(value)))
        return addr

    def lit_cstr(self, s: str) -> int:
        raw = s.encode("ascii") + b"\x00"
        if raw in self._lit_cache:
            return self._lit_cache[raw]
        off = len(self.lit)
        self.lit.extend(raw)
        self._lit_cache[raw] = off
        return off

    def emit(self, op: int, imm: object = None) -> None:
        if op in IMM4_OPS or op == OP_ARG:
            if imm is None:
                raise ValueError(f"opcode {op} requires an immediate")
        elif imm is not None:
            raise ValueError(f"opcode {op} takes no immediate")
        self.insns.append((op, imm))

    def const_i32(self, v: int) -> None:
        self.emit(OP_CONST, i32(v))

    def const_u32(self, v: int) -> None:
        self.emit(OP_CONST, i32(v & 0xFFFFFFFF))

    def const_label(self, name: str) -> None:
        self.emit(OP_CONST, ("label", name))

    def const_lit(self, s: str) -> None:
        self.emit(OP_CONST, ("lit", self.lit_cstr(s)))

    def branch(self, op: int, target_label: str) -> None:
        self.emit(op, ("label", target_label))

    def jump_label(self, target_label: str) -> None:
        self.const_label(target_label)
        self.emit(OP_JUMP)

    def call_label(self, target_label: str) -> None:
        self.const_label(target_label)
        self.emit(OP_CALL)

    def call_trap(self, trap_num: int) -> None:
        self.const_i32(-1 - trap_num)
        self.emit(OP_CALL)

    def build(self) -> bytes:
        while len(self.data) % 4 != 0:
            self.data.append(0)
        data_len = len(self.data)
        lit_len = len(self.lit)
        code = bytearray()
        for op, imm in self.insns:
            code.append(op)
            if op == OP_ARG:
                assert isinstance(imm, int) and 0 <= imm <= 255
                code.append(imm)
            elif op in IMM4_OPS:
                if isinstance(imm, tuple):
                    kind, arg = imm
                    if kind == "label":
                        if arg not in self.labels:
                            raise ValueError(f"undefined label: {arg}")
                        val = self.labels[arg]
                    elif kind == "lit":
                        val = data_len + arg
                    else:
                        raise ValueError(f"unknown reloc kind: {kind}")
                else:
                    assert isinstance(imm, int)
                    val = imm
                code.extend(struct.pack("<i", i32(val)))

        code_offset = 32
        code_len = len(code)
        data_offset = code_offset + code_len
        used_mem = data_len + lit_len
        # Ensure total memory >= min_mem (128 KiB default -> 64 KiB stack top).
        bss_len = max(0x10000, self.min_mem - used_mem)
        header = struct.pack(
            "<8i",
            VM_MAGIC,
            len(self.insns),
            code_offset,
            code_len,
            data_offset,
            data_len,
            lit_len,
            bss_len,
        )
        return header + bytes(code) + bytes(self.data) + bytes(self.lit)


def emit_print_cstr(asm: QvmAsm, print_trap: int, text: str) -> None:
    """Emit trap_Print(text), leaving opStack balanced."""
    asm.const_lit(text)
    asm.emit(OP_ARG, 8)
    asm.call_trap(print_trap)
    asm.emit(OP_POP)


def emit_print_hex32_fn(asm: QvmAsm, fn_label: str, print_trap: int) -> None:
    """Emit helper function `fn_label(u32 val)` printing 8 lowercase hex chars.

    Uses only OP_RSHU/OP_BAND/OP_LOAD1/OP_STORE1 (no division).
    """
    hex_buf = asm.alloc_data(12)
    digits_off = asm.lit_cstr("0123456789abcdef")

    asm.label(fn_label)
    frame = 32
    asm.emit(OP_ENTER, frame)
    for idx in range(8):
        shift = 28 - idx * 4
        asm.const_i32(hex_buf + idx)
        asm.emit(OP_LOCAL, frame + 8)
        asm.emit(OP_LOAD4)
        asm.const_i32(shift)
        asm.emit(OP_RSHU)
        asm.const_i32(15)
        asm.emit(OP_BAND)
        asm.emit(OP_CONST, ("lit", digits_off))
        asm.emit(OP_ADD)
        asm.emit(OP_LOAD1)
        asm.emit(OP_STORE1)
    # NUL terminate
    asm.const_i32(hex_buf + 8)
    asm.const_i32(0)
    asm.emit(OP_STORE1)
    # print_trap(hex_buf)
    asm.const_i32(hex_buf)
    asm.emit(OP_ARG, 8)
    asm.call_trap(print_trap)
    asm.emit(OP_POP)
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)
