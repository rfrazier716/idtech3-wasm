"""Minimal pure-Python QVM (VM_MAGIC) bytecode assembler for virtual-clock oracle.

Self-contained so this oracle has no dependency on other slice oracles.
"""
from __future__ import annotations

import struct

VM_MAGIC = 0x12721444

OP_ENTER = 3
OP_LEAVE = 4
OP_CALL = 5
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
OP_LOAD1 = 27
OP_LOAD4 = 29
OP_STORE1 = 30
OP_STORE4 = 32
OP_ARG = 33
OP_ADD = 38
OP_SUB = 39
OP_MULI = 44
OP_BAND = 46
OP_BXOR = 48
OP_RSHU = 52

IMM4_OPS = {
    OP_ENTER, OP_LEAVE, OP_CONST, OP_LOCAL,
    OP_EQ, OP_NE, OP_LTI, OP_LEI, OP_GTI, OP_GEI,
}


def i32(v: int) -> int:
    v &= 0xFFFFFFFF
    return v - 0x100000000 if v >= 0x80000000 else v


class QvmAsm:
    """Minimal assembler producing a VM_MAGIC .qvm binary in memory."""

    def __init__(self, min_mem: int = 0x20000):
        self.min_mem = min_mem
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
        self.insns.append((op, imm))

    def const_i32(self, v: int) -> None:
        self.emit(OP_CONST, i32(v))

    def const_label(self, name: str) -> None:
        self.emit(OP_CONST, ("label", name))

    def const_lit(self, s: str) -> None:
        self.emit(OP_CONST, ("lit", self.lit_cstr(s)))

    def branch(self, op: int, target_label: str) -> None:
        self.emit(op, ("label", target_label))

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
                        val = self.labels[arg]
                    elif kind == "lit":
                        val = data_len + arg
                    else:
                        raise ValueError(f"unknown reloc: {kind}")
                else:
                    assert isinstance(imm, int)
                    val = imm
                code.extend(struct.pack("<i", i32(val)))

        code_offset = 32
        code_len = len(code)
        data_offset = code_offset + code_len
        used_mem = data_len + lit_len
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
    asm.const_lit(text)
    asm.emit(OP_ARG, 8)
    asm.call_trap(print_trap)
    asm.emit(OP_POP)


def emit_print_hex32_fn(asm: QvmAsm, fn_label: str, print_trap: int) -> None:
    """Emit `fn_label(u32 val)` printing 8 lowercase hex characters."""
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
    asm.const_i32(hex_buf + 8)
    asm.const_i32(0)
    asm.emit(OP_STORE1)
    asm.const_i32(hex_buf)
    asm.emit(OP_ARG, 8)
    asm.call_trap(print_trap)
    asm.emit(OP_POP)
    asm.const_i32(0)
    asm.emit(OP_LEAVE, frame)


def emit_q3_rand_step(asm: QvmAsm, state_addr: int) -> None:
    """Advance Q3 bg_lib.c LCG (`s = s * 69069 + 1`) and push `(s >> 16) & 0x7fff`."""
    asm.const_i32(state_addr)
    asm.const_i32(state_addr)
    asm.emit(OP_LOAD4)
    asm.const_i32(69069)
    asm.emit(OP_MULI)
    asm.const_i32(1)
    asm.emit(OP_ADD)
    asm.emit(OP_STORE4)
    asm.const_i32(state_addr)
    asm.emit(OP_LOAD4)
    asm.const_i32(16)
    asm.emit(OP_RSHU)
    asm.const_i32(0x7FFF)
    asm.emit(OP_BAND)
