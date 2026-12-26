#!/usr/bin/env python3
"""Unit regressions for wasm2qvm lowering sequences.

Guest-level tests cannot force every opcode shape: LLVM canonicalizes
i64 comparisons to lt_u/gt_u/eq and may not lay out an overlapping
block carry. These tests drive the translator helpers directly and
simulate the emitted q3asm subset over frame slots, so every i64
comparison op and the slot-copy order are pinned regardless of what
rustc happens to emit today.
"""
import pathlib
import struct
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from wasm2qvm import Translator


def s32(v):
    v &= 0xFFFFFFFF
    return v - 0x100000000 if v >= 0x80000000 else v


def simulate(lines, slots):
    """Run the emitted asm subset. slots: dict byte-offset -> i32."""
    labels = {}
    for i, line in enumerate(lines):
        if line.startswith('LABEL '):
            labels[line.split()[1]] = i
    stack = []
    pc = 0
    steps = 0
    while pc < len(lines):
        steps += 1
        assert steps < 10000, 'simulation did not terminate'
        parts = lines[pc].split()
        op = parts[0]
        pc += 1
        if op == 'LABEL':
            continue
        if op == 'ADDRL':
            stack.append(int(parts[1]))
        elif op == 'CNSTI4':
            arg = parts[1]
            stack.append(arg if arg.startswith('$') else s32(int(arg)))
        elif op == 'INDIRI4':
            stack.append(slots.get(stack.pop(), 0))
        elif op == 'ASGNI4':
            value = stack.pop()
            slots[stack.pop()] = s32(value)
        elif op == 'JUMPV':
            pc = labels[stack.pop()]
        elif op in ('EQI4', 'NEI4', 'LTI4', 'GTI4', 'LTU4', 'GTU4'):
            b = stack.pop()
            a = stack.pop()
            if op.endswith('U4'):
                a &= 0xFFFFFFFF
                b &= 0xFFFFFFFF
            taken = {
                'EQI4': a == b, 'NEI4': a != b, 'LTI4': a < b,
                'GTI4': a > b, 'LTU4': a < b, 'GTU4': a > b,
            }[op]
            if taken:
                pc = labels[parts[1]]
        elif op in ('BXORI4', 'BORI4', 'BANDI4', 'ADDI4', 'SUBI4'):
            b = stack.pop()
            a = stack.pop()
            stack.append(s32({
                'BXORI4': a ^ b, 'BORI4': a | b, 'BANDI4': a & b,
                'ADDI4': a + b, 'SUBI4': a - b,
            }[op]))
        else:
            raise AssertionError(f'unhandled asm op {op}')
    return slots


def bare_translator():
    tr = Translator.__new__(Translator)
    tr.label_counter = 0
    tr.emitting = True
    tr.out = []
    tr.temp_base_slot = 16
    return tr


class I64CmpTest(unittest.TestCase):
    CASES = [
        # (a, b) with nonzero lo words on both false and true paths,
        # hi-word decisions, and negative values.
        (1, 2), (5, 2), (2, 2), (0x1_0000_0005, 2), (2, 0x1_0000_0005),
        (-5, -2), (-2, -5), (-1, 1), (1, -1),
        (-1, 1), (-0x8000_0000_0000_0000 + 5, 7),
    ]
    OPS = {
        'i64.eq': lambda a, b: a == b,
        'i64.ne': lambda a, b: a != b,
        'i64.lt_s': lambda a, b: a < b,
        'i64.gt_s': lambda a, b: a > b,
        'i64.le_s': lambda a, b: a <= b,
        'i64.ge_s': lambda a, b: a >= b,
        'i64.lt_u': lambda a, b: (a & (1 << 64) - 1) < (b & (1 << 64) - 1),
        'i64.gt_u': lambda a, b: (a & (1 << 64) - 1) > (b & (1 << 64) - 1),
        'i64.le_u': lambda a, b: (a & (1 << 64) - 1) <= (b & (1 << 64) - 1),
        'i64.ge_u': lambda a, b: (a & (1 << 64) - 1) >= (b & (1 << 64) - 1),
    }

    def test_all_ops(self):
        for name, expect in self.OPS.items():
            for a, b in self.CASES:
                with self.subTest(op=name, a=a, b=b):
                    tr = bare_translator()
                    # temps 0,1 = a lo,hi; 2,3 = b lo,hi; result
                    # slot 0 starts holding a.lo, as in real lowering
                    # where the result overwrites the a operand slot.
                    slots = {
                        0: s32(a), 4: s32(a >> 32),
                        16 * 4: s32(a), 17 * 4: s32(a >> 32),
                        18 * 4: s32(b), 19 * 4: s32(b >> 32),
                    }
                    tr.i64_cmp(name, 0)
                    simulate(tr.out, slots)
                    self.assertEqual(slots[0], 1 if expect(a, b) else 0)


class CopySlotsTest(unittest.TestCase):
    def test_overlap_both_directions(self):
        for src, dst in ((10, 9), (9, 10), (10, 8), (8, 10), (10, 10)):
            with self.subTest(src=src, dst=dst):
                tr = bare_translator()
                slots = {4 * (src + i): 100 + i for i in range(3)}
                tr.copy_slots(src, dst, 3)
                simulate(tr.out, slots)
                self.assertEqual(
                    [slots[4 * (dst + i)] for i in range(3)],
                    [100, 101, 102])


class TrapCalled(Exception):
    pass


def simulate2(lines, slots, mem=None, args=()):
    """Simulate helper asm: frame slots, guest byte memory, trap calls.

    Returns (slots, mem, calls) where calls lists (name, arg tuple).
    trap_Error raises TrapCalled, as the host drop would.
    """
    labels = {}
    for i, line in enumerate(lines):
        if line.startswith('LABEL '):
            labels[line.split()[1]] = i
    stack = []
    call_args = []
    calls = []
    pc = 0
    steps = 0
    while pc < len(lines):
        steps += 1
        assert steps < 200000, 'simulation did not terminate'
        parts = lines[pc].split()
        op = parts[0]
        pc += 1
        if op in ('LABEL', 'proc', 'endproc'):
            continue
        elif op in ('ADDRL', 'ADDRF'):
            stack.append(int(parts[1]))
        elif op == 'CNSTI4':
            arg = parts[1]
            stack.append(arg if arg[0].isalpha() or arg[0] == '$'
                         else s32(int(arg)))
        elif op == 'INDIRI4':
            stack.append(slots.get(stack.pop(), 0))
        elif op == 'ASGNI4':
            value = stack.pop()
            slots[stack.pop()] = s32(value)
        elif op == 'INDIRU1':
            stack.append(mem[stack.pop() & 0xFFFFFFFF])
        elif op == 'ASGNI1':
            value = stack.pop()
            mem[stack.pop() & 0xFFFFFFFF] = value & 0xFF
        elif op == 'ARG':
            call_args.append(stack.pop())
        elif op == 'CALL':
            name = stack.pop()
            calls.append((name, tuple(call_args)))
            if name == 'trap_Error':
                raise TrapCalled(calls)
            if name == 'memcpy':
                dst, src, n = (a & 0xFFFFFFFF for a in call_args)
                # Record only; tests assert this is never an overlap,
                # so a plain slice copy models the disjoint case.
                mem[dst:dst + n] = mem[src:src + n]
            call_args = []
            stack.append(0)
        elif op == 'RET':
            stack.pop()
            break
        elif op == 'pop':
            stack.pop()
        elif op == 'JUMPV':
            pc = labels[stack.pop()]
        elif op in ('EQI4', 'NEI4', 'LTI4', 'GTI4', 'LEI4', 'GEI4',
                    'LTU4', 'GTU4', 'LEU4', 'GEU4'):
            b = stack.pop(); a = stack.pop()
            if op.endswith('U4'):
                a &= 0xFFFFFFFF; b &= 0xFFFFFFFF
            taken = {
                'EQI4': a == b, 'NEI4': a != b, 'LTI4': a < b,
                'GTI4': a > b, 'LEI4': a <= b, 'GEI4': a >= b,
                'LTU4': a < b, 'GTU4': a > b, 'LEU4': a <= b,
                'GEU4': a >= b,
            }[op]
            if taken:
                pc = labels[parts[1]]
        elif op in ('BXORI4', 'BORI4', 'BANDI4', 'ADDI4', 'SUBI4',
                    'LSHI4', 'RSHU4'):
            b = stack.pop(); a = stack.pop()
            stack.append(s32({
                'BXORI4': a ^ b, 'BORI4': a | b, 'BANDI4': a & b,
                'ADDI4': a + b, 'SUBI4': a - b,
                'LSHI4': a << (b & 31),
                'RSHU4': (a & 0xFFFFFFFF) >> (b & 31),
            }[op]))
        elif op == 'BCOMI4':
            stack.append(s32(~stack.pop()))
        elif op == 'CVIF4':
            f = struct.unpack('<f', struct.pack('<f', float(stack.pop())))[0]
            stack.append(struct.unpack('<i', struct.pack('<f', f))[0])
        elif op == 'MULF4':
            b = struct.unpack('<f', struct.pack('<i', stack.pop()))[0]
            a = struct.unpack('<f', struct.pack('<i', stack.pop()))[0]
            stack.append(struct.unpack(
                '<i', struct.pack('<f', a * b))[0])
        else:
            raise AssertionError(f'unhandled asm op {op}')
    return slots, mem, calls


class MemmoveHelperTest(unittest.TestCase):
    def run_memmove(self, dst, src, n, size=256):
        tr = bare_translator()
        lines = tr.emit_memmove_helper()
        mem = bytearray((i * 7 + 3) & 0xFF for i in range(size))
        before = bytes(mem)
        slots = {}
        # args arrive in the frame arg area (ADDRF 0,4,8)
        arg_slots = {0: s32(dst), 4: s32(src), 8: s32(n)}
        slots.update(arg_slots)
        _, mem, calls = simulate2(lines, slots, mem)
        return before, bytes(mem), calls

    def check(self, dst, src, n):
        before, after, calls = self.run_memmove(dst, src, n)
        expect = bytearray(before)
        expect[dst:dst + n] = before[src:src + n]
        self.assertEqual(after, bytes(expect),
                         f'memmove({dst},{src},{n})')
        for name, cargs in calls:
            self.assertEqual(name, 'memcpy')
            cd, cs, cn = (a & 0xFFFFFFFF for a in cargs)
            self.assertTrue(
                cn == 0 or cd + cn <= cs or cs + cn <= cd,
                f'memcpy trap on overlapping/equal range {cargs}')

    def test_overlap_dst_below_src(self):
        self.check(10, 14, 28)

    def test_overlap_dst_above_src(self):
        self.check(14, 10, 28)

    def test_equal(self):
        self.check(10, 10, 28)
        _, _, calls = self.run_memmove(10, 10, 28)
        self.assertEqual(calls, [])

    def test_zero_len(self):
        self.check(10, 14, 0)
        self.check(10, 10, 0)
        _, _, calls = self.run_memmove(10, 14, 0)
        self.assertEqual(calls, [])

    def test_disjoint(self):
        self.check(100, 10, 28)
        self.check(10, 100, 28)
        self.check(38, 10, 28)   # adjacent, dst == src + len
        self.check(10, 38, 28)   # adjacent, src == dst + len

    def test_wraparound_never_traps_to_memcpy(self):
        # src + len wraps 32 bits; must not delegate to memcpy.
        # Memory is sized so wrapped byte addresses stay in range.
        tr = bare_translator()
        lines = tr.emit_memmove_helper()
        mem = bytearray(64)
        slots = {0: s32(0xFFFFFFF5), 4: s32(0xFFFFFFF0), 8: 0x20}
        # byte loop would index mem by huge addresses; only assert
        # the branch decision by capping steps via a small mem and
        # catching index errors as proof it took the loop path.
        try:
            _, _, calls = simulate2(lines, slots, mem)
            self.assertEqual(
                [c for c in calls if c[0] == 'memcpy'], [])
        except IndexError:
            pass  # took a byte-loop path, not the memcpy trap


class ConvertI32UTest(unittest.TestCase):
    def test_values(self):
        for x in (0, 1, 0x7FFFFFFF, 0x80000000, 0x80000001,
                  0xC000017F, 0xFFFFFF00, 0xFFFFFFFF, 123456789):
            with self.subTest(x=hex(x)):
                tr = bare_translator()
                tr.m = None
                tr.stack = ['i32']
                tr.stack_base_slot = 0
                tr.frames = [{'base': 0, 'unreachable': False}]
                slots = {0: s32(x)}
                tr.translate_op(('f32.convert_i32_u',))
                simulate2(tr.out, slots)
                expect = struct.unpack(
                    '<i', struct.pack('<f', float(x)))[0]
                self.assertEqual(slots[0], expect)


class I64DivOverflowTest(unittest.TestCase):
    def run_divmod(self, name, a, b):
        tr = bare_translator()
        tr.fail_msg_addr = 4096
        slots = {}
        for i, v in enumerate((a, b)):
            slots[(16 + 2 * i) * 4] = s32(v)
            slots[(17 + 2 * i) * 4] = s32(v >> 32)
        tr.i64_divmod(name, 0)
        simulate2(tr.out, slots)
        return slots[0] & 0xFFFFFFFF | (slots[4] & 0xFFFFFFFF) << 32

    def test_div_s_min_over_neg_one_traps(self):
        with self.assertRaises(TrapCalled):
            self.run_divmod('i64.div_s', -(1 << 63), -1)

    def test_rem_s_min_over_neg_one_is_zero(self):
        self.assertEqual(
            self.run_divmod('i64.rem_s', -(1 << 63), -1), 0)

    def test_div_s_normal(self):
        self.assertEqual(self.run_divmod('i64.div_s', -7, 2),
                         (-3) & (1 << 64) - 1)


if __name__ == '__main__':
    unittest.main()
