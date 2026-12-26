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


if __name__ == '__main__':
    unittest.main()
