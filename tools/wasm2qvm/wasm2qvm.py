#!/usr/bin/env python3
"""wasm -> QVM assembly translator.

Lowering: every wasm operand-stack value lives in a frame slot (memory).
Each op loads inputs from slots, computes on the QVM operand stack, and
stores the result slot. QVM operand depth stays <= ~6 by construction.
Locals are frame slots; params are copied in at entry. Calls use the
q3lcc proc/ARG/CALL/RET convention so q3asm links the output and trap
imports resolve through the negative-address equ table. A peephole
pass over store/load pairs was measured and rejected: it removed 48
of 188k lines on the probe guest (slots are locals read after control
flow, so almost no store is provably dead) and was unsound twice in
testing. Slot traffic is the known code-quality cost; removing it
needs top-of-stack caching in the lowering, not a peephole.

Guest memory layout (contract in guest/README.md): the wasm static
image sits at its linked addresses; translator-owned state (wasm
globals, the function table with type ids, the fail message) lives in
a reserved region starting at __heap_base, inside QVM BSS, initialized
by the vmMain wrapper proc at instruction 0 on first entry. The data
segment therefore contains only the guest's real static data.

Unsupported shapes fail loudly naming the opcode; there is no silent
miscompilation path. Zero external dependencies (stdlib only).
"""
import struct, sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from wasmparse import parse

class TranslateError(Exception):
    pass

SLOTS = {'i32': 1, 'f32': 1, 'funcref': 1, 'externref': 1, 'i64': 2, 'f64': 2}

def slots(t):
    if t not in SLOTS:
        raise TranslateError(f'unsupported value type {t}')
    return SLOTS[t]

def s32(v):
    v &= 0xFFFFFFFF
    return v - 0x100000000 if v >= 0x80000000 else v

BIN_I32 = {'i32.add':'ADDI4','i32.sub':'SUBI4','i32.mul':'MULI4','i32.div_s':'DIVI4',
 'i32.div_u':'DIVU4','i32.rem_s':'MODI4','i32.rem_u':'MODU4','i32.and':'BANDI4',
 'i32.or':'BORI4','i32.xor':'BXORI4','i32.shl':'LSHI4','i32.shr_s':'RSHI4','i32.shr_u':'RSHU4'}
CMP_I32 = {'i32.eq':'EQI4','i32.ne':'NEI4','i32.lt_s':'LTI4','i32.le_s':'LEI4',
 'i32.gt_s':'GTI4','i32.ge_s':'GEI4','i32.lt_u':'LTU4','i32.le_u':'LEU4',
 'i32.gt_u':'GTU4','i32.ge_u':'GEU4'}
BIN_F32 = {'f32.add':'ADDF4','f32.sub':'SUBF4','f32.mul':'MULF4','f32.div':'DIVF4'}
CMP_F32 = {'f32.eq':'EQF4','f32.ne':'NEF4','f32.lt':'LTF4','f32.le':'LEF4',
 'f32.gt':'GTF4','f32.ge':'GEF4'}
LOADS = {  # op: (result type, qvm load, sign-extend bytes or 0, size)
 'i32.load':('i32','INDIRI4',0,4),'i32.load8_s':('i32','INDIRI1',1,1),
 'i32.load8_u':('i32','INDIRU1',0,1),'i32.load16_s':('i32','INDIRI2',2,2),
 'i32.load16_u':('i32','INDIRU2',0,2),'f32.load':('f32','INDIRF4',0,4),
 'i64.load':('i64',None,0,8),'i64.load8_s':('i64','INDIRI1',1,1),
 'i64.load8_u':('i64','INDIRU1',0,1),'i64.load16_s':('i64','INDIRI2',2,2),
 'i64.load16_u':('i64','INDIRU2',0,2),'i64.load32_s':('i64','INDIRI4',4,4),
 'i64.load32_u':('i64','INDIRU4',0,4)}
STORES = {  # op: (value type, qvm store, size)
 'i32.store':('i32','ASGNI4',4),'i32.store8':('i32','ASGNI1',1),
 'i32.store16':('i32','ASGNI2',2),'f32.store':('f32','ASGNF4',4),
 'i64.store':('i64',None,8),'i64.store8':('i64','ASGNI1',1),
 'i64.store16':('i64','ASGNI2',2),'i64.store32':('i64','ASGNI4',4)}

class Func:
    pass

class Translator:
    def __init__(self, m, memory_size=None):
        self.m = m
        self.label_counter = 0
        # functions: imports first, then defined
        self.funcs = []
        for mod, nm, kind, desc in m.imports:
            if kind != 0:
                raise TranslateError(f'unsupported import kind {kind} {mod}.{nm}')
            f = Func()
            # __qvm_<name> imports resolve to the equ symbol <name>
            # (shared math traps; plain names are shadowed by
            # compiler-builtins stubs on wasm32).
            f.name = nm[6:] if nm.startswith('__qvm_') else nm
            f.type = m.types[desc]; f.imported = True
            f.locals = []; f.body = []
            self.funcs.append(f)
        self.n_imports = len(self.funcs)
        for i, (locals_, body) in enumerate(m.codes):
            f = Func(); f.name = f'f{self.n_imports + i}'
            f.type = m.types[m.func_types[i]]; f.imported = False
            f.locals = locals_; f.body = body
            self.funcs.append(f)
        for nm, kind, idx in m.exports:
            if kind == 0:
                self.funcs[idx].name = nm
        if not any(f.name == 'vmMain' for f in self.funcs):
            raise TranslateError('no vmMain export')
        # memory size
        if memory_size is None:
            if not m.memories:
                raise TranslateError('no memory')
            memory_size = m.memories[0][1] * 65536
        if memory_size & (memory_size - 1):
            raise TranslateError(f'memory size {memory_size} not power of two')
        self.memory_size = memory_size
        # data image
        self.image = bytearray()
        for flags, mem, off, blob in m.datas:
            if flags == 1:
                raise TranslateError('passive data segment unsupported')
            if not off or off[0][0] != 'i32.const':
                raise TranslateError(f'data offset expr unsupported: {off}')
            addr = off[0][1]
            if addr < 4:
                raise TranslateError(f'data segment at {addr} collides with null page')
            end = addr + len(blob)
            if end > len(self.image):
                self.image.extend(b'\0' * (end - len(self.image)))
            self.image[addr:end] = blob
        # Reserved region: translator-owned state lives at __heap_base,
        # past the wasm static image and shadow stack, inside QVM BSS.
        # The vmMain wrapper initializes it on first entry, so the data
        # segment holds only real static data (M0 defect 1: allocating
        # globals into the data image inflated it with BSS zeros).
        heap_base = None
        for nm, kind, idx in m.exports:
            if nm == '__heap_base' and kind == 3:
                init = m.globals[idx][2]
                if init and init[0][0] == 'i32.const':
                    heap_base = init[0][1]
        if heap_base is None:
            raise TranslateError(
                'guest must export __heap_base (build_guest.py does); '
                'the reserved region is placed there')
        if heap_base < len(self.image):
            raise TranslateError(
                f'__heap_base {heap_base} overlaps static image '
                f'({len(self.image)} bytes)')
        self.heap_base = heap_base
        addr = (heap_base + 3) & ~3
        self.init_flag_addr = addr
        addr += 4
        self.global_addrs = []
        self.global_inits = []  # list of (addr, word) for wrapper init
        for t, mut, init in m.globals:
            self.global_addrs.append(addr)
            words = [0] * slots(t)
            if init and init[0][0] == 'i32.const':
                words[0] = s32(init[0][1])
            elif init and init[0][0] == 'i64.const':
                words[0] = s32(init[0][1] & 0xFFFFFFFF)
                words[1] = s32((init[0][1] >> 32) & 0xFFFFFFFF)
            elif init and init[0][0] == 'f32.const':
                words[0] = struct.unpack('<i', struct.pack('<f', init[0][1]))[0]
            elif init:
                raise TranslateError(f'global init unsupported: {init}')
            for w in words:
                if w:
                    self.global_inits.append((addr, w))
                addr += 4
        self.reserved_after_globals = addr
        # table
        self.table_size = 0
        self.table_entries = []
        if m.tables:
            if len(m.tables) > 1:
                raise TranslateError('multiple tables unsupported')
            self.table_size = m.tables[0][1][1]
            self.table_entries = [None] * self.table_size
            for flags, table, off, items in m.elements:
                if flags != 0:
                    raise TranslateError(f'element segment flags {flags} unsupported')
                base = off[0][1]
                for j, fn in enumerate(items):
                    self.table_entries[base + j] = fn
        elif m.elements:
            raise TranslateError('element segment without table')
        # Function table entries are (address, type_id) pairs in the
        # reserved region; call_indirect checks both (M0 defect 3).
        self.table_addr = self.reserved_after_globals
        addr = self.table_addr + 8 * self.table_size
        self.fail_msg = b'wasm guest trap\0'
        self.fail_msg = self.fail_msg.ljust((len(self.fail_msg) + 3) & ~3, b'\0')
        self.fail_msg_addr = addr
        addr += len(self.fail_msg)
        self.reserved_end = addr
        if self.reserved_end > self.memory_size - 65536:
            raise TranslateError(
                f'reserved region ends at {self.reserved_end}, past usable '
                f'guest memory {self.memory_size - 65536}')
        # Canonical type ids: structurally equal signatures share an id.
        self.type_ids = {}
        for params, results in m.types:
            key = (tuple(params), tuple(results))
            if key not in self.type_ids:
                self.type_ids[key] = len(self.type_ids) + 1
        # The real vmMain is renamed; a wrapper proc named vmMain sits
        # at instruction 0 and initializes the reserved region once.
        for f in self.funcs:
            if f.name == 'vmMain' and not f.imported:
                f.name = '__qvm_vmMain'

    def new_label(self):
        self.label_counter += 1
        return f'$L{self.label_counter}'

    def translate(self):
        out = []
        out.append('; generated by wasm2qvm translator (tools/wasm2qvm)')
        out.append(f'; reserved region {self.heap_base}..{self.reserved_end} '
                   f'(globals, table, fail msg), memory {self.memory_size}')
        out.append('code')
        # Wrapper vmMain at instruction 0, then defined funcs in order.
        out.extend(self.emit_wrapper())
        for i in range(self.n_imports, len(self.funcs)):
            out.extend(self.translate_func(self.funcs[i], dry=False))
        if any(op[0] == 'memory.copy'
               for f in self.funcs for op in f.body):
            out.extend(self.emit_memmove_helper())
        out.extend(self.emit_data())
        return '\n'.join(out) + '\n'

    def emit_wrapper(self):
        # proc vmMain: initialize reserved region once, forward 13 args.
        out = ['proc vmMain 8 52']
        ready = '$qvm_ready'
        out.append(f'CNSTI4 {self.init_flag_addr}')
        out.append('INDIRI4')
        out.append('CNSTI4 0')
        out.append(f'NEI4 {ready}')
        def store(addr, producer_lines):
            out.append(f'CNSTI4 {addr}')
            out.extend(producer_lines)
            out.append('ASGNI4')
        for addr, word in self.global_inits:
            store(addr, [f'CNSTI4 {word}'])
        for i, fn in enumerate(self.table_entries):
            entry = self.table_addr + 8 * i
            if fn is None:
                continue  # BSS zeros: null address, type id 0
            callee = self.funcs[fn]
            store(entry, [f'CNSTI4 {callee.name}'])
            tid = self.type_ids[(tuple(callee.type[0]), tuple(callee.type[1]))]
            store(entry + 4, [f'CNSTI4 {tid}'])
        for i in range(0, len(self.fail_msg), 4):
            word = struct.unpack('<i', self.fail_msg[i:i+4])[0]
            store(self.fail_msg_addr + i, [f'CNSTI4 {word}'])
        store(self.init_flag_addr, ['CNSTI4 1'])
        out.append(f'LABEL {ready}')
        for i in range(13):
            out.append(f'ADDRF {4 * i}')
            out.append('INDIRI4')
            out.append('ARG')
        out.append('CNSTI4 __qvm_vmMain')
        out.append('CALL')
        out.append('RET')
        out.append('endproc vmMain 8 52')
        return out

    def emit_memmove_helper(self):
        # __qvm_memmove(dst, src, len): wasm memory.copy semantics.
        # Only strictly disjoint ranges delegate to the memcpy trap:
        # the C engine's trap is Com_Memcpy, which is plain memcpy,
        # so any overlap (including dst == src) is undefined there
        # even though the Rust host copy is forward byte-wise.
        # Overlapping ranges copy here, forward when dst < src and
        # backward when src < dst. Disjointness uses unsigned
        # differences, (dst - src) >= len and (src - dst) >= len,
        # which cannot wrap the way src + len can. Locals:
        # 0=dst 1=src 2=len 3=i (byte offsets 0,4,8,12).
        out = ['proc __qvm_memmove 16 12']
        for i in range(3):
            out += [f'ADDRL {4 * i}', f'ADDRF {4 * i}', 'INDIRI4', 'ASGNI4']
        def load(i):
            out.extend([f'ADDRL {4 * i}', 'INDIRI4'])
        # len == 0 or dst == src: nothing to do, and no trap call
        # (memcpy on equal ranges is UB in the C engine too).
        load(2); out += ['CNSTI4 0', 'EQI4 $qvm_mm_done']
        load(0); load(1); out.append('EQI4 $qvm_mm_done')
        # disjoint -> trap; either difference below len is overlap
        load(0); load(1); out.append('SUBI4')
        load(2); out.append('LTU4 $qvm_mm_overlap')
        load(1); load(0); out.append('SUBI4')
        load(2); out.append('LTU4 $qvm_mm_overlap')
        out += ['CNSTI4 $qvm_mm_trap', 'JUMPV']
        out.append('LABEL $qvm_mm_overlap')
        load(0); load(1); out.append('LTU4 $qvm_mm_forward')
        # backward byte loop: i = len; while i { i -= 1; dst[i] = src[i] }
        out += ['ADDRL 12', 'ADDRL 8', 'INDIRI4', 'ASGNI4']
        out.append('LABEL $qvm_mm_bloop')
        load(3); out += ['CNSTI4 0', 'EQI4 $qvm_mm_done']
        out += ['ADDRL 12', 'ADDRL 12', 'INDIRI4', 'CNSTI4 1',
                'SUBI4', 'ASGNI4']
        load(0); load(3); out.append('ADDI4')
        load(1); load(3); out += ['ADDI4', 'INDIRU1', 'ASGNI1']
        out += ['CNSTI4 $qvm_mm_bloop', 'JUMPV']
        # forward byte loop: i = 0; while i != len { dst[i] = src[i]; i += 1 }
        out.append('LABEL $qvm_mm_forward')
        out += ['ADDRL 12', 'CNSTI4 0', 'ASGNI4']
        out.append('LABEL $qvm_mm_floop')
        load(3); load(2); out.append('EQI4 $qvm_mm_done')
        load(0); load(3); out.append('ADDI4')
        load(1); load(3); out += ['ADDI4', 'INDIRU1', 'ASGNI1']
        out += ['ADDRL 12', 'ADDRL 12', 'INDIRI4', 'CNSTI4 1',
                'ADDI4', 'ASGNI4']
        out += ['CNSTI4 $qvm_mm_floop', 'JUMPV']
        out.append('LABEL $qvm_mm_done')
        out += ['CNSTI4 0', 'RET']
        out.append('LABEL $qvm_mm_trap')
        for i in range(3):
            load(i); out.append('ARG')
        out += ['CNSTI4 memcpy', 'CALL', 'RET']
        out.append('endproc __qvm_memmove 16 12')
        return out

    def emit_data(self):
        # Only the guest's real static image. Everything translator-owned
        # is in the reserved BSS region, initialized by the wrapper.
        out = ['data']
        img = bytes(self.image)
        # data segment starts at guest address 4 (q3asm skips the null word)
        end = (len(img) + 3) & ~3
        for addr in range(4, end, 4):
            word = img[addr:addr+4].ljust(4, b'\0')
            out.append(f'byte 4 {struct.unpack("<i", word)[0]}')
        data_used = max(end, 4)
        bss = self.memory_size - data_used - 65536  # q3asm appends program stack
        if bss < 0:
            raise TranslateError(f'data {data_used} exceeds memory {self.memory_size}')
        out.append('bss')
        out.append(f'skip {bss}')
        return out

    # ---------- per-function ----------
    def translate_func(self, f, dry):
        # pass 1 (dry) computes frame sizes; pass 2 emits
        self.f = f
        params, results = f.type
        self.params, self.results = params, results
        # QVM RET carries one word. A defined function returning i64
        # takes a hidden out-pointer as an extra final parameter and
        # stores lo/hi through it; call sites pass the result slot
        # address. Imports (traps) return at most one word by contract.
        self.i64_result = results == ['i64']
        eff_params = list(params) + (['i32'] if self.i64_result else [])
        self.all_locals = eff_params + list(f.locals)
        # wasm local index -> all_locals index (hidden param shifts locals)
        shift = 1 if self.i64_result else 0
        self.local_map = [i if i < len(params) else i + shift
                          for i in range(len(params) + len(f.locals))]
        self.hidden_local = len(params) if self.i64_result else None
        self.local_off = []
        off = 0
        for t in self.all_locals:
            self.local_off.append(off); off += slots(t)
        self.local_slots = off
        if dry:
            self.stack_base_slot = self.local_slots
            self.temp_base_slot = self.local_slots + 4096
            self.save_base_slot = self.temp_base_slot + 16
            self.max_stack_slots = 0
            self.max_outgoing = 1
            self.run_body(emit=False)
            return self.max_stack_slots, self.max_outgoing
        max_stack, max_out = self.translate_func(f, dry=True)
        max_save = self.max_save_slots
        self.stack_base_slot = self.local_slots
        self.temp_base_slot = self.local_slots + max_stack
        self.n_temps = 16
        self.save_base_slot = self.temp_base_slot + self.n_temps
        locals_bytes = 4 * (self.save_base_slot + max_save)
        outgoing_bytes = 4 * max_out
        if 8 + outgoing_bytes >= 256:
            raise TranslateError(f'{f.name}: outgoing args {outgoing_bytes} exceed ARG range')
        self.emitting = True
        self.out = [f'proc {f.name} {locals_bytes} {outgoing_bytes}']
        # copy params into local slots
        poff = 0
        for i, t in enumerate(eff_params):
            for s in range(slots(t)):
                self.emit(f'ADDRL {4*(self.local_off[i]+s)}')
                self.emit(f'ADDRF {4*(poff+s)}')
                self.emit('INDIRI4')
                self.emit('ASGNI4')
            poff += slots(t)
        self.run_body(emit=True)
        self.emit('endproc')
        return self.out

    def emit(self, line):
        if self.emitting:
            self.out.append(line)

    def slot_addr(self, slot):
        return 4 * slot

    def load_slot(self, slot):
        self.emit(f'ADDRL {self.slot_addr(slot)}')
        self.emit('INDIRI4')

    def store_slot_from(self, slot, producer):
        """producer() leaves one word on the operand stack."""
        self.emit(f'ADDRL {self.slot_addr(slot)}')
        producer()
        self.emit('ASGNI4')

    def const(self, v):
        self.emit(f'CNSTI4 {s32(v)}')

    def temp(self, i):
        return self.temp_base_slot + i

    def fail_seq(self):
        lbl = self.new_label()
        self.emit(f'CNSTI4 {self.fail_msg_addr}')
        self.emit('ARG')
        self.emit('CNSTI4 trap_Error')
        self.emit('CALL')
        self.emit('pop')
        self.emit(f'LABEL {lbl}')
        self.const(0)  # placeholder replaced below
        self.out.pop() if self.emitting else None
        self.emit(f'CNSTI4 {lbl}')
        self.emit('JUMPV')

    # stack simulation state
    def stack_slot_off(self, pos):
        return self.stack_base_slot + sum(slots(t) for t in self.stack[:pos])

    def push(self, t):
        self.stack.append(t)
        if not self.emitting:
            total = sum(slots(x) for x in self.stack)
            self.max_stack_slots = max(self.max_stack_slots, total)

    def pop(self, expect=None):
        frame = self.frames[-1]
        if len(self.stack) <= frame['base']:
            if frame['unreachable']:
                return expect or 'i32'
            raise TranslateError(f'{self.f.name}: stack underflow')
        t = self.stack.pop()
        return t

    def result_slot(self):
        """Slot offset where the next pushed value will live."""
        return self.stack_base_slot + sum(slots(t) for t in self.stack)

    def copy_slots(self, src, dst, n):
        # Overlap-safe order, as memmove: dst < src copies forward
        # (each source slot is read before the destination reaches
        # it), dst > src copies backward. Branch carry copies move
        # values down to the block base, so the forward case is the
        # hot one; reversing it overwrites lo with hi before lo is
        # read (Neon review, Dec 2026).
        order = range(n) if dst < src else range(n - 1, -1, -1)
        for s in order:
            if src + s != dst + s:
                self.store_slot_from(dst + s, lambda s=s: self.load_slot(src + s))

    def carry_types(self, frame):
        return frame['params'] if frame['kind'] == 'loop' else frame['results']

    def branch_to(self, depth, conditional):
        frame = self.frames[-1 - depth]
        carry = self.carry_types(frame)
        n = sum(slots(t) for t in carry)
        src = self.stack_base_slot + sum(slots(t) for t in self.stack) - n
        dst = self.stack_base_slot + sum(slots(t) for t in self.stack[:frame['base']])
        target = frame['head'] if frame['kind'] == 'loop' else frame['end']
        if not conditional:
            self.copy_slots(src, dst, n)
            self.emit(f'CNSTI4 {target}')
            self.emit('JUMPV')
        else:
            # cond already popped; its slot is above the carry values
            cond_slot = src + n
            tramp = self.new_label()
            after = self.new_label()
            self.load_slot(cond_slot)
            self.const(0)
            self.emit(f'NEI4 {tramp}')
            self.emit(f'CNSTI4 {after}')
            self.emit('JUMPV')
            self.emit(f'LABEL {tramp}')
            self.copy_slots(src, dst, n)
            self.emit(f'CNSTI4 {target}')
            self.emit('JUMPV')
            self.emit(f'LABEL {after}')

    def mark_unreachable(self):
        frame = self.frames[-1]
        frame['unreachable'] = True
        del self.stack[frame['base']:]

    def run_body(self, emit):
        self.emitting = emit
        self.stack = []
        self.save_depth = 0
        self.max_save_slots = 0
        self.frames = [{'kind': 'block', 'params': [], 'results': self.results,
                        'base': 0, 'unreachable': False,
                        'end': self.new_label(), 'head': None}]
        for op in self.f.body:
            self.translate_op(op)
        # fallthrough return (also emitted after unreachable ends; the
        # preceding RET/fail loop means it is never reached there)
        if not self.frames or not self.frames[-1]['unreachable']:
            self.emit_return()

    def emit_return(self):
        if len(self.results) == 0:
            self.const(0)
        elif self.i64_result:
            for s in range(2):
                self.load_slot(self.local_off[self.hidden_local])
                if s:
                    self.const(4)
                    self.emit('ADDI4')
                self.load_slot(self.stack_base_slot + s)
                self.emit('ASGNI4')
            self.const(0)
        elif len(self.results) == 1 and slots(self.results[0]) == 1:
            self.load_slot(self.stack_base_slot)
        else:
            raise TranslateError(f'{self.f.name}: multi-value return unsupported')
        self.emit('RET')

    def block_type(self, bt):
        if bt == -64:
            return [], []
        if bt < 0:
            t = { -1:'i32', -2:'i64', -3:'f32', -4:'f64', -5:'v128' }.get(bt)
            if t is None:
                raise TranslateError(f'blocktype {bt}')
            return [], [t]
        return self.m.types[bt]

    def translate_op(self, op):
        name = op[0]
        m = self.m
        # --- control ---
        if name in ('block', 'loop', 'if'):
            params, results = self.block_type(op[1])
            if name == 'if':
                self.pop('i32')
            base = len(self.stack) - len(params)
            frame = {'kind': name, 'params': params, 'results': results,
                     'base': base, 'unreachable': False,
                     'end': self.new_label(), 'head': self.new_label()}
            if name == 'if':
                frame['else'] = self.new_label()
                # Save params: the then-arm overwrites the base slots
                # with its results, but the else-arm must receive the
                # original params. (Latent M0 bug; fmt code has
                # if/else with params and corrupted its state.)
                n = sum(slots(x) for x in params)
                frame['save_off'] = self.save_depth
                frame['save_n'] = n
                self.save_depth += n
                self.max_save_slots = max(self.max_save_slots, self.save_depth)
                src = self.stack_base_slot + sum(
                    slots(x) for x in self.stack[:base])
                self.copy_slots(src, self.save_base_slot + frame['save_off'], n)
                cond_slot = self.result_slot()  # cond slot, above params
                self.load_slot(cond_slot)
                self.const(0)
                self.emit(f"EQI4 {frame['else']}")
            if name == 'loop':
                self.emit(f"LABEL {frame['head']}")
            self.frames.append(frame)
            return
        if name == 'else':
            frame = self.frames[-1]
            # copy results to base slots, jump to end, start else arm
            carry = frame['results']
            n = sum(slots(t) for t in carry)
            src = self.stack_base_slot + sum(slots(t) for t in self.stack) - n
            dst = self.stack_base_slot + sum(slots(t) for t in self.stack[:frame['base']])
            if not frame['unreachable']:
                self.copy_slots(src, dst, n)
                self.emit(f"CNSTI4 {frame['end']}")
                self.emit('JUMPV')
            self.emit(f"LABEL {frame['else']}")
            frame['kind'] = 'else'
            frame['unreachable'] = False
            # Restore the params saved at if-entry.
            dst = self.stack_base_slot + sum(
                slots(x) for x in self.stack[:frame['base']])
            self.copy_slots(self.save_base_slot + frame['save_off'], dst,
                            frame['save_n'])
            del self.stack[frame['base']:]
            for t in frame['params']:
                self.push(t)
            return
        if name == 'end':
            frame = self.frames.pop()
            if frame['kind'] in ('if', 'else'):
                self.save_depth -= frame.get('save_n', 0)
            if not self.frames:
                return  # function end
            carry = frame['results']
            n = sum(slots(t) for t in carry)
            src = self.stack_base_slot + sum(slots(t) for t in self.stack) - n
            dst = self.stack_base_slot + sum(slots(t) for t in self.stack[:frame['base']])
            if not frame['unreachable']:
                self.copy_slots(src, dst, n)
            if frame['kind'] == 'if':
                # no else arm: false path lands here with params in place;
                # params == results slots already at base when types match
                self.emit(f"LABEL {frame['else']}")
            self.emit(f"LABEL {frame['end']}")
            del self.stack[frame['base']:]
            for t in carry:
                self.push(t)
            return
        if name == 'br':
            self.branch_to(op[1], conditional=False)
            self.mark_unreachable()
            return
        if name == 'br_if':
            self.pop('i32')
            self.branch_to(op[1], conditional=True)
            return
        if name == 'br_table':
            targets, default = op[1]
            self.pop('i32')
            idx_slot = self.result_slot()
            for i, depth in enumerate(targets):
                tramp = self.new_label(); after = self.new_label()
                self.load_slot(idx_slot); self.const(i)
                self.emit(f'EQI4 {tramp}')
                self.emit(f'CNSTI4 {after}'); self.emit('JUMPV')
                self.emit(f'LABEL {tramp}')
                self.branch_to(depth, conditional=False)
                self.emit(f'LABEL {after}')
            self.branch_to(default, conditional=False)
            self.mark_unreachable()
            return
        if name == 'return':
            if not self.frames[-1]['unreachable']:
                # results are top of stack; move to base slots first
                n = sum(slots(t) for t in self.results)
                src = self.stack_base_slot + sum(slots(t) for t in self.stack) - n
                self.copy_slots(src, self.stack_base_slot, n)
                self.emit_return()
            self.mark_unreachable()
            return
        if name == 'unreachable':
            if not self.frames[-1]['unreachable']:
                self.fail_seq()
            self.mark_unreachable()
            return
        if name == 'nop':
            return
        if name == 'drop':
            self.pop(); return
        # --- calls ---
        if name in ('call', 'call_indirect'):
            if name == 'call':
                callee = self.funcs[op[1]]
                cparams, cresults = callee.type
                callee_name = callee.name
                index_slot = None
            else:
                cparams, cresults = m.types[op[1][0]]
                callee_name = None
                self.pop('i32')
                index_slot = self.result_slot()
            arg_slots = []
            for t in reversed(cparams):
                self.pop(t)
            base = self.result_slot()
            off = base
            for t in cparams:
                arg_slots.append((off, slots(t))); off += slots(t)
            i64_res = cresults == ['i64']
            if name == 'call' and callee.imported and i64_res:
                raise TranslateError(
                    f'{self.f.name}: import {callee_name} returns i64; '
                    'traps return at most one word')
            if len(cresults) > 1:
                raise TranslateError(f'{self.f.name}: multi-value call result unsupported')
            if not self.emitting:
                self.max_outgoing = max(
                    self.max_outgoing,
                    sum(s for _, s in arg_slots) + (1 if i64_res else 0), 1)
            result_slot = base
            if cresults and not i64_res:
                self.emit(f'ADDRL {self.slot_addr(result_slot)}')
            if name == 'call_indirect':
                # bounds, null, and signature (type id) checks; the
                # entry address lands in temp 0. Entry stride is 8:
                # (address, type_id) in the reserved region.
                ok = self.new_label()
                self.load_slot(index_slot); self.const(self.table_size)
                self.emit(f'LTU4 {ok}')
                self.fail_seq()
                self.emit(f'LABEL {ok}')
                def entry_addr(extra):
                    self.const(self.table_addr)
                    self.load_slot(index_slot); self.const(3)
                    self.emit('LSHI4'); self.emit('ADDI4')
                    if extra:
                        self.const(extra); self.emit('ADDI4')
                    self.emit('INDIRI4')
                self.store_slot_from(self.temp(0), lambda: entry_addr(0))
                ok2 = self.new_label()
                self.load_slot(self.temp(0)); self.const(0)
                self.emit(f'NEI4 {ok2}')
                self.fail_seq()
                self.emit(f'LABEL {ok2}')
                tid = self.type_ids[(tuple(cparams), tuple(cresults))]
                self.store_slot_from(self.temp(1), lambda: entry_addr(4))
                ok3 = self.new_label()
                self.load_slot(self.temp(1)); self.const(tid)
                self.emit(f'EQI4 {ok3}')
                self.fail_seq()
                self.emit(f'LABEL {ok3}')
            for off, n in arg_slots:
                for s in range(n):
                    self.load_slot(off + s)
                    self.emit('ARG')
            if i64_res:
                self.emit(f'ADDRL {self.slot_addr(result_slot)}')
                self.emit('ARG')
            if name == 'call':
                self.emit(f'CNSTI4 {callee_name}')
            else:
                self.load_slot(self.temp(0))
            self.emit('CALL')
            if cresults and not i64_res:
                self.emit('ASGNI4')
                self.push(cresults[0])
            elif i64_res:
                self.emit('pop')
                self.push('i64')
            else:
                self.emit('pop')
            return
        # --- locals / globals ---
        if name == 'local.get':
            t = self.all_locals[self.local_map[op[1]]]
            dst = self.result_slot()
            for s in range(slots(t)):
                self.store_slot_from(dst + s,
                    lambda s=s: self.load_slot(self.local_off[self.local_map[op[1]]] + s))
            self.push(t); return
        if name in ('local.set', 'local.tee'):
            t = self.all_locals[self.local_map[op[1]]]
            if name == 'local.set':
                self.pop(t)
                src = self.result_slot()
            else:
                src = self.result_slot() - slots(t)
            for s in range(slots(t)):
                self.store_slot_from(self.local_off[self.local_map[op[1]]] + s,
                    lambda s=s: self.load_slot(src + s))
            return
        if name == 'global.get':
            t = m.globals[op[1]][0]
            dst = self.result_slot()
            for s in range(slots(t)):
                addr = self.global_addrs[op[1]] + 4 * s
                self.store_slot_from(dst + s, lambda addr=addr: (
                    self.const(addr), self.emit('INDIRI4')))
            self.push(t); return
        if name == 'global.set':
            t = m.globals[op[1]][0]
            self.pop(t); src = self.result_slot()
            for s in range(slots(t)):
                addr = self.global_addrs[op[1]] + 4 * s
                self.emit(f'CNSTI4 {addr}')
                self.load_slot(src + s)
                self.emit('ASGNI4')
            return
        # --- constants ---
        if name == 'i32.const':
            dst = self.result_slot()
            self.store_slot_from(dst, lambda: self.const(op[1]))
            self.push('i32'); return
        if name == 'f32.const':
            dst = self.result_slot()
            bits = struct.unpack('<i', struct.pack('<f', op[1]))[0]
            self.store_slot_from(dst, lambda: self.const(bits))
            self.push('f32'); return
        if name == 'i64.const':
            dst = self.result_slot()
            self.store_slot_from(dst, lambda: self.const(op[1] & 0xFFFFFFFF))
            self.store_slot_from(dst + 1, lambda: self.const((op[1] >> 32) & 0xFFFFFFFF))
            self.push('i64'); return
        # --- memory ---
        if name in LOADS:
            t, qop, sex, size = LOADS[name]
            align, offset = op[1]
            self.pop('i32'); addr_slot = self.result_slot()
            dst = addr_slot
            if t == 'i64' and size == 8:
                # dst aliases addr_slot: park the address in a temp before
                # the lo store overwrites it, or the hi load reads the lo
                # value as an address (the M2 String corruption bug).
                self.copy_slots(addr_slot, self.temp(0), 1)
                for s in range(2):
                    def prod(s=s):
                        self.load_slot(self.temp(0))
                        if offset + 4 * s:
                            self.const(offset + 4 * s); self.emit('ADDI4')
                        self.emit('INDIRI4')
                    self.store_slot_from(dst + s, prod)
            elif t == 'i64':  # narrow load, sign/zero extend to 64
                def prod():
                    self.load_slot(addr_slot)
                    if offset:
                        self.const(offset); self.emit('ADDI4')
                    self.emit(qop)
                    # sex == 4 is i64.load32_s: INDIRI4 already loads
                    # the signed word, and CVII4 only takes 1 or 2
                    # (q3asm rejects CVII4 4). The hi word below is
                    # the sign extension.
                    if sex in (1, 2):
                        self.emit(f'CVII4 {sex}')
                self.store_slot_from(dst, prod)
                if sex:
                    # hi = sign extension of lo
                    lbl = self.new_label(); done = self.new_label()
                    self.store_slot_from(dst + 1, lambda: self.const(0))
                    self.load_slot(dst); self.const(0)
                    self.emit(f'GEI4 {lbl}')
                    self.store_slot_from(dst + 1, lambda: self.const(-1))
                    self.emit(f'LABEL {lbl}')
                else:
                    self.store_slot_from(dst + 1, lambda: self.const(0))
            else:
                def prod():
                    self.load_slot(addr_slot)
                    if offset:
                        self.const(offset); self.emit('ADDI4')
                    self.emit(qop)
                    if sex:
                        self.emit(f'CVII4 {sex}')
                self.store_slot_from(dst, prod)
            self.push(t); return
        if name in STORES:
            t, qop, size = STORES[name]
            align, offset = op[1]
            self.pop(t); val_slot = self.result_slot()
            self.pop('i32'); addr_slot = self.result_slot()
            if t == 'i64' and size == 8:
                for s in range(2):
                    self.load_slot(addr_slot)
                    if offset + 4 * s:
                        self.const(offset + 4 * s); self.emit('ADDI4')
                    self.load_slot(val_slot + s)
                    self.emit('ASGNI4')
            else:
                self.load_slot(addr_slot)
                if offset:
                    self.const(offset); self.emit('ADDI4')
                self.load_slot(val_slot)
                self.emit(qop)
            return
        if name == 'memory.size':
            dst = self.result_slot()
            self.store_slot_from(dst, lambda: self.const(self.memory_size // 65536))
            self.push('i32'); return
        if name == 'memory.grow':
            raise TranslateError('memory.grow unsupported: guest memory is fixed at load')
        if name in ('memory.copy', 'memory.fill'):
            # Outlined, never a byte loop at the call site: fill is
            # the memset trap directly, copy goes through the shared
            # __qvm_memmove helper (emit_memmove_helper), which uses
            # the memcpy trap for non-overlapping ranges and a
            # backward loop only for the overlapping case the trap's
            # forward copy would corrupt. The inline byte loop cost
            # roughly 32 QVM instructions per byte and expanded at
            # every site (Neon review, Dec 2026: a 53,772-byte
            # snapshot copy in pushcube-cgame was ~1.7M instructions).
            # memcpy/memset equ symbols exist in every module
            # family's syscall table (game/cgame/ui all define them).
            self.pop('i32'); len_slot = self.result_slot()
            self.pop('i32'); src_slot = self.result_slot()
            self.pop('i32'); dst_slot = self.result_slot()
            if not self.emitting:
                self.max_outgoing = max(self.max_outgoing, 3)
            for slot in (dst_slot, src_slot, len_slot):
                self.load_slot(slot)
                self.emit('ARG')
            self.emit('CNSTI4 __qvm_memmove' if name == 'memory.copy'
                      else 'CNSTI4 memset')
            self.emit('CALL')
            self.emit('pop')
            return
        # --- numeric i32/f32 ---
        if name in BIN_I32 or name in BIN_F32:
            t = 'i32' if name in BIN_I32 else 'f32'
            qop = BIN_I32.get(name) or BIN_F32.get(name)
            self.pop(t); b = self.result_slot()
            self.pop(t); a = self.result_slot()
            self.store_slot_from(a, lambda: (
                self.load_slot(a), self.load_slot(b), self.emit(qop)))
            self.push(t); return
        if name == 'i32.eqz':
            self.pop('i32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            true_l = self.new_label(); done = self.new_label()
            self.store_slot_from(a, lambda: self.const(0))
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'NEI4 {done}')
            self.store_slot_from(a, lambda: self.const(1))
            self.emit(f'LABEL {done}')
            self.push('i32'); return
        if name == 'select' or name == 'select_t':
            self.pop('i32'); cond = self.result_slot()
            t2 = self.pop(); b = self.result_slot()
            t1 = self.pop(); a = self.result_slot()
            n = slots(t1)
            true_l = self.new_label(); done = self.new_label()
            self.load_slot(cond); self.const(0)
            self.emit(f'NEI4 {true_l}')
            self.copy_slots(b, a, n)
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {true_l}')
            # a already holds val1
            self.emit(f'LABEL {done}')
            self.push(t1); return
        # --- conversions / misc handled in numeric2 ---
        if self.numeric2(name, op):
            return
        raise TranslateError(f'unsupported opcode {name} in {self.f.name}')

    def numeric2(self, name, op):
        # comparisons (i32/f32) with correct bool materialization
        if name in CMP_I32 or name in CMP_F32:
            t = 'i32' if name in CMP_I32 else 'f32'
            qop = CMP_I32.get(name) or CMP_F32.get(name)
            self.pop(t); b = self.result_slot()
            self.pop(t); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            self.copy_slots(b, self.temp(1), 1)
            true_l = self.new_label(); done = self.new_label()
            self.load_slot(self.temp(0)); self.load_slot(self.temp(1))
            self.emit(f'{qop} {true_l}')
            self.store_slot_from(a, lambda: self.const(0))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {true_l}')
            self.store_slot_from(a, lambda: self.const(1))
            self.emit(f'LABEL {done}')
            self.push('i32'); return True
        if name in ('i32.clz', 'i32.ctz', 'i32.popcnt'):
            self.pop('i32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            self.bit_count32(name, a)
            self.push('i32'); return True
        if name in ('i32.rotl', 'i32.rotr'):
            self.pop('i32'); amt = self.result_slot()
            self.pop('i32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            self.store_slot_from(self.temp(1), lambda: (
                self.load_slot(amt), self.const(31), self.emit('BANDI4')))
            zero = self.new_label(); done = self.new_label()
            self.load_slot(self.temp(1)); self.const(0)
            self.emit(f'EQI4 {zero}')
            shl_op, shr_op = ('LSHI4', 'RSHU4') if name == 'i32.rotl' else ('RSHU4', 'LSHI4')
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.load_slot(self.temp(1)),
                self.emit(shl_op),
                self.load_slot(self.temp(0)),
                self.const(32), self.load_slot(self.temp(1)), self.emit('SUBI4'),
                self.emit(shr_op), self.emit('BORI4')))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {zero}')
            self.copy_slots(self.temp(0), a, 1)
            self.emit(f'LABEL {done}')
            self.push('i32'); return True
        if name == 'f32.nearest':
            # Round half to even: trunc(x + copysign(0.5 - epsilon, x))
            # is wrong at ties; use the CVFI contract instead: this
            # engine's OP_CVFI is exactly round-ties-even to i32, but
            # nearest must stay f32 and handle large values. For
            # |x| >= 2^23 the value is already integral. Below that,
            # x + 2^23 - 2^23 rounds to nearest even in f32 arithmetic
            # (the classic trick), sign-symmetric via abs.
            self.pop('f32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            big = self.new_label(); done = self.new_label()
            # if |x| >= 8388608 or NaN, result is x
            self.store_slot_from(self.temp(1), lambda: (
                self.load_slot(self.temp(0)), self.const(0x7FFFFFFF),
                self.emit('BANDI4')))
            self.load_slot(self.temp(1))
            self.const(struct.unpack('<i', struct.pack('<f', 8388608.0))[0])
            self.emit(f'GEF4 {big}')
            # sign in temp2, magnitude rounded in temp1
            self.store_slot_from(self.temp(2), lambda: (
                self.load_slot(self.temp(0)), self.const(-2147483648),
                self.emit('BANDI4')))
            magic = struct.unpack('<i', struct.pack('<f', 8388608.0))[0]
            self.store_slot_from(self.temp(1), lambda: (
                self.load_slot(self.temp(1)), self.const(magic),
                self.emit('ADDF4'), self.const(magic), self.emit('SUBF4')))
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(1)), self.load_slot(self.temp(2)),
                self.emit('BORI4')))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {big}')
            self.copy_slots(self.temp(0), a, 1)
            self.emit(f'LABEL {done}')
            self.push('f32'); return True
        if name in ('i32.trunc_f32_s', 'i32.trunc_f32_u'):
            # Non-saturating trunc: NaN or out of range traps in wasm.
            # Check range first, then reuse the saturating sequence.
            self.pop('f32'); a = self.result_slot()
            self.copy_slots(a, self.temp(6), 1)
            ok = self.new_label()
            # NaN: x != x
            self.load_slot(self.temp(6)); self.load_slot(self.temp(6))
            self.emit(f'EQF4 {ok}')
            self.fail_seq()
            self.emit(f'LABEL {ok}')
            lo, hi = (-2147483648.0, 2147483648.0) if name.endswith('_s') \
                else (-1.0, 4294967296.0)
            # signed: fail if x < -2147483648.0 or x >= 2147483648.0
            # unsigned: fail if x <= -1.0 or x >= 4294967296.0
            bad = self.new_label(); good = self.new_label()
            self.load_slot(self.temp(6))
            self.const(struct.unpack('<i', struct.pack('<f', lo))[0])
            self.emit(f'{"LTF4" if name.endswith("_s") else "LEF4"} {bad}')
            self.load_slot(self.temp(6))
            self.const(struct.unpack('<i', struct.pack('<f', hi))[0])
            self.emit(f'GEF4 {bad}')
            self.emit(f'CNSTI4 {good}'); self.emit('JUMPV')
            self.emit(f'LABEL {bad}')
            self.fail_seq()
            self.emit(f'LABEL {good}')
            self.copy_slots(self.temp(6), a, 1)
            self.trunc_sat_f32(a, unsigned=name.endswith('_u'))
            self.push('i32'); return True
        if name == 'f32.neg':
            self.pop('f32'); a = self.result_slot()
            self.store_slot_from(a, lambda: (self.load_slot(a), self.emit('NEGF4')))
            self.push('f32'); return True
        if name == 'f32.abs':
            self.pop('f32'); a = self.result_slot()
            self.store_slot_from(a, lambda: (
                self.load_slot(a), self.const(0x7FFFFFFF), self.emit('BANDI4')))
            self.push('f32'); return True
        if name == 'f32.copysign':
            self.pop('f32'); b = self.result_slot()
            self.pop('f32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1); self.copy_slots(b, self.temp(1), 1)
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.const(0x7FFFFFFF), self.emit('BANDI4'),
                self.load_slot(self.temp(1)), self.const(-2147483648), self.emit('BANDI4'),
                self.emit('BORI4')))
            self.push('f32'); return True
        if name in ('f32.min', 'f32.max'):
            self.pop('f32'); b = self.result_slot()
            self.pop('f32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1); self.copy_slots(b, self.temp(1), 1)
            # NaN propagation: if a!=a or b!=b result is NaN (use a+b)
            nan_l = self.new_label(); pick_b = self.new_label(); done = self.new_label()
            self.load_slot(self.temp(0)); self.load_slot(self.temp(0))
            self.emit(f'NEF4 {nan_l}')
            self.load_slot(self.temp(1)); self.load_slot(self.temp(1))
            self.emit(f'NEF4 {nan_l}')
            qop = 'LTF4' if name == 'f32.min' else 'GTF4'
            # if b < a (min) pick b; equal: sign of zero matters, use bit ops:
            # min(+0,-0) = -0: or of bits when equal; max: and of bits.
            self.load_slot(self.temp(1)); self.load_slot(self.temp(0))
            self.emit(f'{qop} {pick_b}')
            self.load_slot(self.temp(0)); self.load_slot(self.temp(1))
            self.emit(f'NEF4 {done}')  # a != b and a is the winner; a stays
            # equal (incl zeros): combine sign bits
            comb = 'BORI4' if name == 'f32.min' else 'BANDI4'
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.load_slot(self.temp(1)),
                self.emit(comb)))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {pick_b}')
            self.copy_slots(self.temp(1), a, 1)
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {nan_l}')
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.load_slot(self.temp(1)),
                self.emit('ADDF4')))
            self.emit(f'LABEL {done}')
            self.push('f32'); return True
        if name in ('f32.sqrt', 'f32.floor', 'f32.ceil'):
            sym = {'f32.sqrt': 'sqrt', 'f32.floor': 'floor', 'f32.ceil': 'ceil'}[name]
            self.pop('f32'); a = self.result_slot()
            if not self.emitting:
                self.max_outgoing = max(self.max_outgoing, 1)
            self.emit(f'ADDRL {self.slot_addr(a)}')
            self.load_slot(a); self.emit('ARG')
            self.emit(f'CNSTI4 {sym}'); self.emit('CALL'); self.emit('ASGNI4')
            self.push('f32'); return True
        if name == 'f32.trunc':
            # trunc(x) = floor for x>=0, ceil for x<0 (NaN: floor(NaN)=NaN)
            self.pop('f32'); a = self.result_slot()
            if not self.emitting:
                self.max_outgoing = max(self.max_outgoing, 1)
            neg_l = self.new_label(); done = self.new_label()
            self.load_slot(a); self.const(0)
            self.emit(f'LTF4 {neg_l}')
            self.emit(f'ADDRL {self.slot_addr(a)}')
            self.load_slot(a); self.emit('ARG')
            self.emit('CNSTI4 floor'); self.emit('CALL'); self.emit('ASGNI4')
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {neg_l}')
            self.emit(f'ADDRL {self.slot_addr(a)}')
            self.load_slot(a); self.emit('ARG')
            self.emit('CNSTI4 ceil'); self.emit('CALL'); self.emit('ASGNI4')
            self.emit(f'LABEL {done}')
            self.push('f32'); return True
        if name == 'i32.reinterpret_f32' or name == 'f32.reinterpret_i32':
            t = 'i32' if name.startswith('i32') else 'f32'
            self.pop('f32' if t == 'i32' else 'i32')
            self.push(t); return True
        if name == 'f32.convert_i32_s':
            self.pop('i32'); a = self.result_slot()
            self.store_slot_from(a, lambda: (self.load_slot(a), self.emit('CVIF4')))
            self.push('f32'); return True
        if name == 'f32.convert_i32_u':
            self.pop('i32'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 1)
            neg_l = self.new_label(); done = self.new_label()
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'LTI4 {neg_l}')
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.emit('CVIF4')))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {neg_l}')
            # x >= 2^31: ((x >>u 1) | (x & 1)) as f32 * 2. The
            # shifted value fits i32 and the sticky low bit makes
            # the single CVIF4 rounding land on the correctly
            # rounded result; (x & 0x7fffffff) + 2^31 rounded twice
            # (Neon review, Dec 2026: 0xC000017F was one ulp high).
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.const(1),
                self.emit('RSHU4'),
                self.load_slot(self.temp(0)), self.const(1),
                self.emit('BANDI4'), self.emit('BORI4'),
                self.emit('CVIF4'),
                self.const(struct.unpack('<i', struct.pack('<f', 2.0))[0]),
                self.emit('MULF4')))
            self.emit(f'LABEL {done}')
            self.push('f32'); return True
        if name in ('f32.convert_i64_s', 'f32.convert_i64_u'):
            # Author code converting i64/u64 values (times, hashes,
            # scores) to f32, including through float formatting of a
            # converted value. QVM CVIF4 only converts i32, and a
            # hi/lo float sum would round twice, so this is a
            # bit-level correctly rounded sequence; see
            # convert_i64_to_f32. f64.convert_* stays unsupported:
            # the result would be an f64, which QVM cannot hold, and
            # build_guest rejects every f64.* opcode by name.
            self.pop('i64'); a = self.result_slot()
            self.convert_i64_to_f32(a, signed=name.endswith('_s'))
            self.push('f32'); return True
        if name in ('i32.trunc_sat_f32_s', 'i32.trunc_sat_f32_u'):
            self.pop('f32'); a = self.result_slot()
            self.trunc_sat_f32(a, unsigned=name.endswith('_u'))
            self.push('i32'); return True
        if name in ('i32.extend8_s', 'i32.extend16_s'):
            self.pop('i32'); a = self.result_slot()
            n = 1 if name == 'i32.extend8_s' else 2
            self.store_slot_from(a, lambda: (
                self.load_slot(a), self.emit(f'CVII4 {n}')))
            self.push('i32'); return True
        # --- i64 subset ---
        if name == 'i32.wrap_i64':
            self.pop('i64')
            self.push('i32'); return True  # lo slot already in place
        if name in ('i64.extend_i32_s', 'i64.extend_i32_u'):
            self.pop('i32'); a = self.result_slot()
            if name.endswith('_u'):
                self.store_slot_from(a + 1, lambda: self.const(0))
            else:
                lbl = self.new_label()
                self.store_slot_from(a + 1, lambda: self.const(0))
                self.load_slot(a); self.const(0)
                self.emit(f'GEI4 {lbl}')
                self.store_slot_from(a + 1, lambda: self.const(-1))
                self.emit(f'LABEL {lbl}')
            self.push('i64'); return True
        if name in ('i64.extend8_s', 'i64.extend16_s', 'i64.extend32_s'):
            self.pop('i64'); a = self.result_slot()
            n = {'i64.extend8_s': 1, 'i64.extend16_s': 2, 'i64.extend32_s': 0}[name]
            if n:
                self.store_slot_from(a, lambda: (
                    self.load_slot(a), self.emit(f'CVII4 {n}')))
            lbl = self.new_label()
            self.store_slot_from(a + 1, lambda: self.const(0))
            self.load_slot(a); self.const(0)
            self.emit(f'GEI4 {lbl}')
            self.store_slot_from(a + 1, lambda: self.const(-1))
            self.emit(f'LABEL {lbl}')
            self.push('i64'); return True
        if name in ('i64.add', 'i64.sub', 'i64.and', 'i64.or', 'i64.xor'):
            self.pop('i64'); b = self.result_slot()
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2); self.copy_slots(b, self.temp(2), 2)
            qop = {'i64.add':'ADDI4','i64.sub':'SUBI4','i64.and':'BANDI4',
                   'i64.or':'BORI4','i64.xor':'BXORI4'}[name]
            self.store_slot_from(a, lambda: (
                self.load_slot(self.temp(0)), self.load_slot(self.temp(2)),
                self.emit(qop)))
            if name in ('i64.add', 'i64.sub'):
                # carry/borrow into hi: add: ((x&y)|((x|y)&~sum))>>31
                # sub: borrow = ((~x&y)|((~x|y)&diff))>>31  [diff = x-y]
                def hi_prod():
                    self.load_slot(self.temp(1)); self.load_slot(self.temp(3))
                    self.emit(qop)
                    # carry term
                    if name == 'i64.add':
                        self.load_slot(self.temp(0)); self.load_slot(self.temp(2))
                        self.emit('BANDI4')
                        self.load_slot(self.temp(0)); self.load_slot(self.temp(2))
                        self.emit('BORI4')
                        self.load_slot(a); self.emit('BCOMI4'); self.emit('BANDI4')
                        self.emit('BORI4')
                    else:
                        self.load_slot(self.temp(0)); self.emit('BCOMI4')
                        self.load_slot(self.temp(2)); self.emit('BANDI4')
                        self.load_slot(self.temp(0)); self.emit('BCOMI4')
                        self.load_slot(self.temp(2)); self.emit('BORI4')
                        self.load_slot(a); self.emit('BANDI4')
                        self.emit('BORI4')
                    self.const(31); self.emit('RSHU4')
                    self.emit(qop)
                self.store_slot_from(a + 1, hi_prod)
            else:
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(1)), self.load_slot(self.temp(3)),
                    self.emit(qop)))
            self.push('i64'); return True
        if name == 'i64.eqz':
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2)
            done = self.new_label()
            self.store_slot_from(a, lambda: self.const(0))
            self.load_slot(self.temp(0)); self.load_slot(self.temp(1))
            self.emit('BORI4'); self.const(0)
            self.emit(f'NEI4 {done}')
            self.store_slot_from(a, lambda: self.const(1))
            self.emit(f'LABEL {done}')
            self.push('i32'); return True
        if name in ('i64.eq', 'i64.ne', 'i64.lt_u', 'i64.lt_s', 'i64.gt_u',
                    'i64.gt_s', 'i64.le_u', 'i64.le_s', 'i64.ge_u', 'i64.ge_s'):
            self.pop('i64'); b = self.result_slot()
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2); self.copy_slots(b, self.temp(2), 2)
            self.i64_cmp(name, a)
            self.push('i32'); return True
        if name in ('i64.shl', 'i64.shr_u', 'i64.shr_s'):
            self.pop('i32'); amt = self.result_slot()
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2)
            self.store_slot_from(self.temp(2), lambda: (
                self.load_slot(amt), self.const(63), self.emit('BANDI4')))
            zero_l = self.new_label(); big_l = self.new_label(); done = self.new_label()
            self.load_slot(self.temp(2)); self.const(0)
            self.emit(f'EQI4 {zero_l}')
            self.load_slot(self.temp(2)); self.const(32)
            self.emit(f'GEI4 {big_l}')
            # 1..31
            if name == 'i64.shl':
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(1)), self.load_slot(self.temp(2)),
                    self.emit('LSHI4'),
                    self.load_slot(self.temp(0)),
                    self.const(32), self.load_slot(self.temp(2)), self.emit('SUBI4'),
                    self.emit('RSHU4'), self.emit('BORI4')))
                self.store_slot_from(a, lambda: (
                    self.load_slot(self.temp(0)), self.load_slot(self.temp(2)),
                    self.emit('LSHI4')))
            elif name == 'i64.shr_u':
                self.store_slot_from(a, lambda: (
                    self.load_slot(self.temp(0)), self.load_slot(self.temp(2)),
                    self.emit('RSHU4'),
                    self.load_slot(self.temp(1)),
                    self.const(32), self.load_slot(self.temp(2)), self.emit('SUBI4'),
                    self.emit('LSHI4'), self.emit('BORI4')))
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(1)), self.load_slot(self.temp(2)),
                    self.emit('RSHU4')))
            else:  # shr_s
                self.store_slot_from(a, lambda: (
                    self.load_slot(self.temp(0)), self.load_slot(self.temp(2)),
                    self.emit('RSHU4'),
                    self.load_slot(self.temp(1)),
                    self.const(32), self.load_slot(self.temp(2)), self.emit('SUBI4'),
                    self.emit('LSHI4'), self.emit('BORI4')))
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(1)), self.load_slot(self.temp(2)),
                    self.emit('RSHI4')))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {big_l}')
            # amt 32..63: shift by amt-32 across words
            if name == 'i64.shl':
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(0)),
                    self.load_slot(self.temp(2)), self.const(32), self.emit('SUBI4'),
                    self.emit('LSHI4')))
                self.store_slot_from(a, lambda: self.const(0))
            elif name == 'i64.shr_u':
                self.store_slot_from(a, lambda: (
                    self.load_slot(self.temp(1)),
                    self.load_slot(self.temp(2)), self.const(32), self.emit('SUBI4'),
                    self.emit('RSHU4')))
                self.store_slot_from(a + 1, lambda: self.const(0))
            else:
                self.store_slot_from(a, lambda: (
                    self.load_slot(self.temp(1)),
                    self.load_slot(self.temp(2)), self.const(32), self.emit('SUBI4'),
                    self.emit('RSHI4')))
                self.store_slot_from(a + 1, lambda: (
                    self.load_slot(self.temp(1)), self.const(31), self.emit('RSHI4')))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {zero_l}')
            self.copy_slots(self.temp(0), a, 2)
            self.emit(f'LABEL {done}')
            self.push('i64'); return True
        if name in ('i64.mul', 'i64.div_s', 'i64.div_u', 'i64.rem_s', 'i64.rem_u'):
            self.pop('i64'); b = self.result_slot()
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2)
            self.copy_slots(b, self.temp(2), 2)
            if name == 'i64.mul':
                self.i64_mul(a)
            else:
                self.i64_divmod(name, a)
            self.push('i64'); return True
        if name in ('i64.rotl', 'i64.rotr'):
            self.pop('i32'); amt = self.result_slot()
            self.pop('i64'); a = self.result_slot()
            # rotl(x, n) = (x << n) | (x >>u (64 - n)); reuse shift
            # lowering by synthesizing through temps is complex, so
            # implement with the same word-level cases as shifts.
            self.i64_rot(name, a, amt)
            self.push('i64'); return True
        if name in ('i64.clz', 'i64.ctz', 'i64.popcnt'):
            self.pop('i64'); a = self.result_slot()
            self.copy_slots(a, self.temp(0), 2)
            self.i64_count(name, a)
            self.push('i64'); return True
        return False


    # ---------- bit counting / i64 mul-div (M2 breadth) ----------
    # Temp-slot asm helpers. Temps are frame slots; every sequence here
    # leaves the QVM operand stack balanced.

    def bit_count32(self, name, result):
        """temp0 = input word; result slot = count. Uses temp1, temp2."""
        if name == 'i32.popcnt':
            # SWAR popcount, branch-free.
            def step(mask, shift, sub=False):
                self.store_slot_from(self.temp(0), lambda: (
                    self.load_slot(self.temp(0)),
                    self.load_slot(self.temp(0)), self.const(shift),
                    self.emit('RSHU4'), self.const(mask), self.emit('BANDI4'),
                    self.emit('SUBI4' if sub else 'ADDI4')))
            # x -= (x >> 1) & 0x55555555
            self.store_slot_from(self.temp(0), lambda: (
                self.load_slot(self.temp(0)),
                self.load_slot(self.temp(0)), self.const(1), self.emit('RSHU4'),
                self.const(0x55555555), self.emit('BANDI4'), self.emit('SUBI4')))
            # x = (x & 0x33333333) + ((x >> 2) & 0x33333333)
            self.store_slot_from(self.temp(0), lambda: (
                self.load_slot(self.temp(0)), self.const(0x33333333),
                self.emit('BANDI4'),
                self.load_slot(self.temp(0)), self.const(2), self.emit('RSHU4'),
                self.const(0x33333333), self.emit('BANDI4'), self.emit('ADDI4')))
            # x = (x + (x >> 4)) & 0x0f0f0f0f
            self.store_slot_from(self.temp(0), lambda: (
                self.load_slot(self.temp(0)),
                self.load_slot(self.temp(0)), self.const(4), self.emit('RSHU4'),
                self.emit('ADDI4'), self.const(0x0F0F0F0F), self.emit('BANDI4')))
            # x += x >> 8; x += x >> 16; result = x & 63
            for shift in (8, 16):
                self.store_slot_from(self.temp(0), lambda shift=shift: (
                    self.load_slot(self.temp(0)),
                    self.load_slot(self.temp(0)), self.const(shift),
                    self.emit('RSHU4'), self.emit('ADDI4')))
            self.store_slot_from(result, lambda: (
                self.load_slot(self.temp(0)), self.const(63), self.emit('BANDI4')))
            return
        # clz / ctz by loop; at most 32 iterations, correctness first.
        loop = self.new_label(); done = self.new_label()
        self.store_slot_from(result, lambda: self.const(0))
        self.emit(f'LABEL {loop}')
        if name == 'i32.clz':
            # stop when top bit set or count == 32
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'LTI4 {done}')
        else:
            self.load_slot(self.temp(0)); self.const(1)
            self.emit('BANDI4'); self.const(0)
            self.emit(f'NEI4 {done}')
        self.load_slot(result); self.const(32)
        self.emit(f'GEI4 {done}')
        shift_op = 'LSHI4' if name == 'i32.clz' else 'RSHU4'
        self.store_slot_from(self.temp(0), lambda: (
            self.load_slot(self.temp(0)), self.const(1), self.emit(shift_op)))
        self.store_slot_from(result, lambda: (
            self.load_slot(result), self.const(1), self.emit('ADDI4')))
        self.emit(f'CNSTI4 {loop}'); self.emit('JUMPV')
        self.emit(f'LABEL {done}')

    def i64_count(self, name, result):
        """temp0/temp1 = lo/hi input; result pair = count (hi zero)."""
        if name == 'i64.popcnt':
            self.copy_slots(self.temp(0), self.temp(4), 1)
            # bit_count32 reads temp0; run for lo, save, then hi.
            self.bit_count32('i32.popcnt', self.temp(5))
            self.copy_slots(self.temp(1), self.temp(0), 1)
            self.bit_count32('i32.popcnt', self.temp(6))
            self.store_slot_from(result, lambda: (
                self.load_slot(self.temp(5)), self.load_slot(self.temp(6)),
                self.emit('ADDI4')))
            self.store_slot_from(result + 1, lambda: self.const(0))
            return
        # clz: hi != 0 ? clz(hi) : 32 + clz(lo); ctz mirrored.
        first, second = (self.temp(1), self.temp(0)) if name == 'i64.clz' \
            else (self.temp(0), self.temp(1))
        inner = 'i32.clz' if name == 'i64.clz' else 'i32.ctz'
        use_second = self.new_label(); done = self.new_label()
        self.load_slot(first); self.const(0)
        self.emit(f'EQI4 {use_second}')
        self.copy_slots(first, self.temp(0), 1)
        self.bit_count32(inner, result)
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {use_second}')
        self.copy_slots(second, self.temp(0), 1)
        self.bit_count32(inner, result)
        self.store_slot_from(result, lambda: (
            self.load_slot(result), self.const(32), self.emit('ADDI4')))
        self.emit(f'LABEL {done}')
        self.store_slot_from(result + 1, lambda: self.const(0))

    def i64_rot(self, name, a, amt):
        """Rotate i64 at stack slot a by amt slot (masked to 63)."""
        self.copy_slots(a, self.temp(0), 2)
        self.store_slot_from(self.temp(2), lambda: (
            self.load_slot(amt), self.const(63), self.emit('BANDI4')))
        # Normalize rotr to rotl by 64-n (n=0 stays 0 via mask).
        if name == 'i64.rotr':
            self.store_slot_from(self.temp(2), lambda: (
                self.const(64), self.load_slot(self.temp(2)),
                self.emit('SUBI4'), self.const(63), self.emit('BANDI4')))
        # result = shl(x, n) | shr_u(x, 64-n); compute both halves with
        # the word cases. temp3 = 64-n masked (0 when n=0 handled by
        # branching to copy).
        zero = self.new_label(); done = self.new_label()
        self.load_slot(self.temp(2)); self.const(0)
        self.emit(f'EQI4 {zero}')
        self.store_slot_from(self.temp(3), lambda: (
            self.const(64), self.load_slot(self.temp(2)), self.emit('SUBI4')))
        # shl part into temp4/temp5, shr part into temp6/temp7.
        self.i64_shift_pair('shl', self.temp(0), self.temp(2), self.temp(4))
        self.i64_shift_pair('shr_u', self.temp(0), self.temp(3), self.temp(6))
        self.store_slot_from(a, lambda: (
            self.load_slot(self.temp(4)), self.load_slot(self.temp(6)),
            self.emit('BORI4')))
        self.store_slot_from(a + 1, lambda: (
            self.load_slot(self.temp(5)), self.load_slot(self.temp(7)),
            self.emit('BORI4')))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {zero}')
        self.copy_slots(self.temp(0), a, 2)
        self.emit(f'LABEL {done}')

    def i64_shift_pair(self, kind, src, amt, dst):
        """dst pair = src pair shifted by amt slot (1..63 assumed for
        the cross-word path; amt 0 and >=64 are not produced by rot).
        Uses temp8 as scratch flag slot."""
        big = self.new_label(); done = self.new_label()
        self.load_slot(amt); self.const(32)
        self.emit(f'GEI4 {big}')
        if kind == 'shl':
            self.store_slot_from(dst + 1, lambda: (
                self.load_slot(src + 1), self.load_slot(amt), self.emit('LSHI4'),
                self.load_slot(src),
                self.const(32), self.load_slot(amt), self.emit('SUBI4'),
                self.emit('RSHU4'), self.emit('BORI4')))
            self.store_slot_from(dst, lambda: (
                self.load_slot(src), self.load_slot(amt), self.emit('LSHI4')))
        else:
            self.store_slot_from(dst, lambda: (
                self.load_slot(src), self.load_slot(amt), self.emit('RSHU4'),
                self.load_slot(src + 1),
                self.const(32), self.load_slot(amt), self.emit('SUBI4'),
                self.emit('LSHI4'), self.emit('BORI4')))
            self.store_slot_from(dst + 1, lambda: (
                self.load_slot(src + 1), self.load_slot(amt), self.emit('RSHU4')))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {big}')
        if kind == 'shl':
            self.store_slot_from(dst + 1, lambda: (
                self.load_slot(src),
                self.load_slot(amt), self.const(32), self.emit('SUBI4'),
                self.emit('LSHI4')))
            self.store_slot_from(dst, lambda: self.const(0))
        else:
            self.store_slot_from(dst, lambda: (
                self.load_slot(src + 1),
                self.load_slot(amt), self.const(32), self.emit('SUBI4'),
                self.emit('RSHU4')))
            self.store_slot_from(dst + 1, lambda: self.const(0))
        self.emit(f'LABEL {done}')

    def i64_mul(self, result):
        """temp0/1 = a, temp2/3 = b; result pair = a * b (low 64).
        Shift-add over b bits; 64 iterations worst case."""
        # temp4/5 = running result, temp6/7 = shifted a, temp8/9 = b copy
        for dst, src in ((4, 0), (5, 1), (8, 2), (9, 3)):
            self.copy_slots(self.temp(src), self.temp(dst), 1) \
                if dst in (8, 9) else None
        self.copy_slots(self.temp(0), self.temp(6), 2)
        self.store_slot_from(self.temp(4), lambda: self.const(0))
        self.store_slot_from(self.temp(5), lambda: self.const(0))
        loop = self.new_label(); skip = self.new_label(); done = self.new_label()
        self.emit(f'LABEL {loop}')
        self.load_slot(self.temp(8)); self.load_slot(self.temp(9))
        self.emit('BORI4'); self.const(0)
        self.emit(f'EQI4 {done}')
        self.load_slot(self.temp(8)); self.const(1); self.emit('BANDI4')
        self.const(0)
        self.emit(f'EQI4 {skip}')
        self.i64_add_pair(self.temp(4), self.temp(6))
        self.emit(f'LABEL {skip}')
        self.i64_shl1_pair(self.temp(6))
        self.i64_shr1_pair(self.temp(8))
        self.emit(f'CNSTI4 {loop}'); self.emit('JUMPV')
        self.emit(f'LABEL {done}')
        self.copy_slots(self.temp(4), result, 2)

    def i64_add_pair(self, dst, src):
        """dst pair += src pair (unsigned carry). Uses temp10."""
        self.copy_slots(dst, self.temp(10), 1)
        self.store_slot_from(dst, lambda: (
            self.load_slot(self.temp(10)), self.load_slot(src),
            self.emit('ADDI4')))
        # carry = ((x & y) | ((x | y) & ~sum)) >> 31
        self.store_slot_from(dst + 1, lambda: (
            self.load_slot(dst + 1), self.load_slot(src + 1),
            self.emit('ADDI4'),
            self.load_slot(self.temp(10)), self.load_slot(src),
            self.emit('BANDI4'),
            self.load_slot(self.temp(10)), self.load_slot(src),
            self.emit('BORI4'),
            self.load_slot(dst), self.emit('BCOMI4'), self.emit('BANDI4'),
            self.emit('BORI4'),
            self.const(31), self.emit('RSHU4'), self.emit('ADDI4')))

    def i64_shl1_pair(self, pair):
        self.store_slot_from(pair + 1, lambda: (
            self.load_slot(pair + 1), self.const(1), self.emit('LSHI4'),
            self.load_slot(pair), self.const(31), self.emit('RSHU4'),
            self.emit('BORI4')))
        self.store_slot_from(pair, lambda: (
            self.load_slot(pair), self.const(1), self.emit('LSHI4')))

    def i64_shr1_pair(self, pair):
        self.store_slot_from(pair, lambda: (
            self.load_slot(pair), self.const(1), self.emit('RSHU4'),
            self.load_slot(pair + 1), self.const(31), self.emit('LSHI4'),
            self.emit('BORI4')))
        self.store_slot_from(pair + 1, lambda: (
            self.load_slot(pair + 1), self.const(1), self.emit('RSHU4')))

    def i64_divmod(self, name, result):
        """temp0/1 = dividend, temp2/3 = divisor; result pair.
        Restoring long division on magnitudes; signs fixed after.
        Division by zero fails through trap_Error (wasm traps)."""
        signed = name.endswith('_s')
        want_rem = name.startswith('i64.rem')
        if name == 'i64.div_s':
            # i64::MIN / -1 overflows; wasm traps (rem_s is 0 there).
            ok_ovf = self.new_label()
            self.load_slot(self.temp(1))
            self.const(-0x80000000)
            self.emit(f'NEI4 {ok_ovf}')
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'NEI4 {ok_ovf}')
            self.load_slot(self.temp(2)); self.const(-1)
            self.emit(f'NEI4 {ok_ovf}')
            self.load_slot(self.temp(3)); self.const(-1)
            self.emit(f'NEI4 {ok_ovf}')
            self.fail_seq()
            self.emit(f'LABEL {ok_ovf}')
        # temp4 = sign flags (bit0 dividend neg, bit1 divisor neg)
        self.store_slot_from(self.temp(4), lambda: self.const(0))
        if signed:
            for pair, bit in ((0, 1), (2, 2)):
                pos = self.new_label()
                self.load_slot(self.temp(pair + 1)); self.const(0)
                self.emit(f'GEI4 {pos}')
                self.store_slot_from(self.temp(4), lambda bit=bit: (
                    self.load_slot(self.temp(4)), self.const(bit),
                    self.emit('BORI4')))
                self.i64_neg_pair(self.temp(pair))
                self.emit(f'LABEL {pos}')
        # divisor zero check
        ok = self.new_label()
        self.load_slot(self.temp(2)); self.load_slot(self.temp(3))
        self.emit('BORI4'); self.const(0)
        self.emit(f'NEI4 {ok}')
        self.fail_seq()
        self.emit(f'LABEL {ok}')
        # temp5/6 = remainder, temp7/8 = quotient, temp9 = counter
        for tmp in (5, 6, 7, 8):
            self.store_slot_from(self.temp(tmp), lambda: self.const(0))
        self.store_slot_from(self.temp(9), lambda: self.const(64))
        loop = self.new_label(); done = self.new_label()
        no_sub = self.new_label()
        self.emit(f'LABEL {loop}')
        self.load_slot(self.temp(9)); self.const(0)
        self.emit(f'EQI4 {done}')
        # remainder = (remainder << 1) | top bit of dividend
        self.i64_shl1_pair(self.temp(5))
        self.store_slot_from(self.temp(5), lambda: (
            self.load_slot(self.temp(5)),
            self.load_slot(self.temp(1)), self.const(31), self.emit('RSHU4'),
            self.emit('BORI4')))
        self.i64_shl1_pair(self.temp(0))
        self.i64_shl1_pair(self.temp(7))
        # if remainder >= divisor: remainder -= divisor; quotient |= 1
        self.i64_cmp_ge(self.temp(5), self.temp(2), no_sub)
        self.i64_sub_pair(self.temp(5), self.temp(2))
        self.store_slot_from(self.temp(7), lambda: (
            self.load_slot(self.temp(7)), self.const(1), self.emit('BORI4')))
        self.emit(f'LABEL {no_sub}')
        self.store_slot_from(self.temp(9), lambda: (
            self.load_slot(self.temp(9)), self.const(1), self.emit('SUBI4')))
        self.emit(f'CNSTI4 {loop}'); self.emit('JUMPV')
        self.emit(f'LABEL {done}')
        src = self.temp(5) if want_rem else self.temp(7)
        self.copy_slots(src, result, 2)
        if signed:
            # quotient sign = xor of signs; remainder sign = dividend.
            neg = self.new_label(); fin = self.new_label()
            if want_rem:
                self.load_slot(self.temp(4)); self.const(1)
                self.emit('BANDI4'); self.const(0)
                self.emit(f'NEI4 {neg}')
            else:
                self.store_slot_from(self.temp(10), lambda: (
                    self.load_slot(self.temp(4)), self.const(1),
                    self.emit('BANDI4'),
                    self.load_slot(self.temp(4)), self.const(1),
                    self.emit('RSHU4'), self.const(1), self.emit('BANDI4'),
                    self.emit('BXORI4')))
                self.load_slot(self.temp(10)); self.const(0)
                self.emit(f'NEI4 {neg}')
            self.emit(f'CNSTI4 {fin}'); self.emit('JUMPV')
            self.emit(f'LABEL {neg}')
            self.i64_neg_pair(result)
            self.emit(f'LABEL {fin}')

    def i64_neg_pair(self, pair):
        """pair = -pair (two's complement). Uses temp11."""
        self.store_slot_from(pair, lambda: (
            self.const(0), self.load_slot(pair), self.emit('SUBI4')))
        # hi = -hi - (lo != 0 ? 1 : 0); after lo negation, borrow iff
        # original lo != 0 iff new lo != 0.
        borrow = self.new_label(); done = self.new_label()
        self.load_slot(pair); self.const(0)
        self.emit(f'NEI4 {borrow}')
        self.store_slot_from(pair + 1, lambda: (
            self.const(0), self.load_slot(pair + 1), self.emit('SUBI4')))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {borrow}')
        self.store_slot_from(pair + 1, lambda: (
            self.const(-1), self.load_slot(pair + 1), self.emit('SUBI4')))
        self.emit(f'LABEL {done}')

    def i64_cmp_ge(self, a, b, jump_if_less):
        """Jump to jump_if_less if a pair < b pair (unsigned)."""
        less = jump_if_less
        ge = self.new_label()
        self.load_slot(a + 1); self.load_slot(b + 1)
        self.emit(f'LTU4 {less}')
        self.load_slot(a + 1); self.load_slot(b + 1)
        self.emit(f'GTU4 {ge}')
        self.load_slot(a); self.load_slot(b)
        self.emit(f'LTU4 {less}')
        self.emit(f'LABEL {ge}')

    def i64_sub_pair(self, dst, src):
        """dst pair -= src pair. Uses temp10."""
        self.copy_slots(dst, self.temp(10), 1)
        self.store_slot_from(dst, lambda: (
            self.load_slot(self.temp(10)), self.load_slot(src),
            self.emit('SUBI4')))
        # borrow = ((~x & y) | ((~x | y) & diff)) >> 31
        self.store_slot_from(dst + 1, lambda: (
            self.load_slot(dst + 1), self.load_slot(src + 1),
            self.emit('SUBI4'),
            self.load_slot(self.temp(10)), self.emit('BCOMI4'),
            self.load_slot(src), self.emit('BANDI4'),
            self.load_slot(self.temp(10)), self.emit('BCOMI4'),
            self.load_slot(src), self.emit('BORI4'),
            self.load_slot(dst), self.emit('BANDI4'),
            self.emit('BORI4'),
            self.const(31), self.emit('RSHU4'), self.emit('SUBI4')))

    def i64_cmp(self, name, result):
        # temps 0,1 = a lo,hi ; 2,3 = b lo,hi
        true_l = self.new_label(); false_l = self.new_label(); done = self.new_label()
        signed = name.endswith('_s')
        if name in ('i64.eq', 'i64.ne'):
            self.load_slot(self.temp(0)); self.load_slot(self.temp(2))
            self.emit('BXORI4')
            self.load_slot(self.temp(1)); self.load_slot(self.temp(3))
            self.emit('BXORI4'); self.emit('BORI4'); self.const(0)
            self.emit(f'{"EQI4" if name == "i64.eq" else "NEI4"} {true_l}')
        else:
            # normalize to lt: gt swaps, le = not gt, ge = not lt
            swap = name.startswith('i64.gt') or name.startswith('i64.le')
            negate = name.startswith('i64.le') or name.startswith('i64.ge')
            ah, bh = (self.temp(3), self.temp(1)) if swap else (self.temp(1), self.temp(3))
            al, bl = (self.temp(2), self.temp(0)) if swap else (self.temp(0), self.temp(2))
            hi_cmp = 'LTI4' if signed else 'LTU4'
            hi_gt = 'GTI4' if signed else 'GTU4'
            self.load_slot(ah); self.load_slot(bh)
            self.emit(f'{hi_cmp} {true_l if not negate else false_l}')
            self.load_slot(ah); self.load_slot(bh)
            self.emit(f'{hi_gt} {false_l if not negate else true_l}')
            self.load_slot(al); self.load_slot(bl)
            self.emit(f'LTU4 {true_l if not negate else false_l}')
            if negate:
                # not lt: fallthrough here means a>=b... careful:
                # hi equal and lo not less => ge true
                self.emit(f'CNSTI4 {true_l}'); self.emit('JUMPV')
        self.emit(f'LABEL {false_l}')
        self.store_slot_from(result, lambda: self.const(0))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {true_l}')
        self.store_slot_from(result, lambda: self.const(1))
        self.emit(f'LABEL {done}')

    def convert_i64_to_f32(self, a, signed):
        """a pair = i64/u64 input, result f32 overwrites slot a.
        Correctly rounded (nearest, ties to even) for every input.

        Bit-level, not a hi/lo float sum: converting the two words
        separately and adding rounds the hi word, the lo word, and
        the sum, which can land one ulp off the true value. Instead
        normalize the magnitude so its top bit is bit 63, take the
        top 24 bits as the mantissa, and round on the next bit with
        the remaining bits as sticky. The exponent field is
        190 - clz(magnitude), at most 191 (u64::MAX rounds to 2^64),
        so the result is never infinite and zero maps to +0.

        Temps: 0/1 magnitude pair (clobbered by the clz count),
        2/3 magnitude copy for the shift, 4 clz, 5/6 normalized
        pair, 7 exponent field, 8 mantissa, 9 sign bit, 10 scratch.
        """
        self.copy_slots(a, self.temp(0), 2)
        self.store_slot_from(self.temp(9), lambda: self.const(0))
        done = self.new_label()
        if signed:
            pos = self.new_label()
            self.load_slot(self.temp(1)); self.const(0)
            self.emit(f'GEI4 {pos}')
            self.store_slot_from(self.temp(9),
                                 lambda: self.const(-2147483648))
            # Magnitude; i64::MIN negates to 2^63, exact in u64.
            self.i64_neg_pair(self.temp(0))
            self.emit(f'LABEL {pos}')
        # Zero: result +0 regardless of sign handling above.
        nonzero = self.new_label()
        self.load_slot(self.temp(0)); self.load_slot(self.temp(1))
        self.emit('BORI4'); self.const(0)
        self.emit(f'NEI4 {nonzero}')
        self.store_slot_from(a, lambda: self.const(0))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {nonzero}')
        # Preserve the magnitude: i64_count clobbers temp0/temp1.
        self.copy_slots(self.temp(0), self.temp(2), 2)
        self.i64_count('i64.clz', self.temp(4))
        # Exponent field = (63 - clz) + 127.
        self.store_slot_from(self.temp(7), lambda: (
            self.const(190), self.load_slot(self.temp(4)),
            self.emit('SUBI4')))
        # Normalize: shift left by clz so the top bit is bit 63.
        # i64_shift_pair assumes a nonzero amount (a zero shift
        # would compute a 32-bit cross-word shift), so copy instead.
        shift = self.new_label(); have_norm = self.new_label()
        self.load_slot(self.temp(4)); self.const(0)
        self.emit(f'NEI4 {shift}')
        self.copy_slots(self.temp(2), self.temp(5), 2)
        self.emit(f'CNSTI4 {have_norm}'); self.emit('JUMPV')
        self.emit(f'LABEL {shift}')
        self.i64_shift_pair('shl', self.temp(2), self.temp(4),
                            self.temp(5))
        self.emit(f'LABEL {have_norm}')
        # Mantissa = top 24 bits (hi word >> 8, implicit bit set).
        self.store_slot_from(self.temp(8), lambda: (
            self.load_slot(self.temp(6)), self.const(8),
            self.emit('RSHU4')))
        # Round bit is hi bit 7; sticky is everything below it.
        # Round up iff round bit set and (sticky set or mantissa odd).
        round_up = self.new_label(); have_mant = self.new_label()
        self.store_slot_from(self.temp(10), lambda: (
            self.load_slot(self.temp(6)), self.const(7),
            self.emit('RSHU4'), self.const(1), self.emit('BANDI4')))
        self.load_slot(self.temp(10)); self.const(0)
        self.emit(f'EQI4 {have_mant}')
        self.store_slot_from(self.temp(10), lambda: (
            self.load_slot(self.temp(6)), self.const(0x7F),
            self.emit('BANDI4'), self.load_slot(self.temp(5)),
            self.emit('BORI4')))
        self.load_slot(self.temp(10)); self.const(0)
        self.emit(f'NEI4 {round_up}')
        self.load_slot(self.temp(8)); self.const(1)
        self.emit('BANDI4'); self.const(0)
        self.emit(f'EQI4 {have_mant}')
        self.emit(f'LABEL {round_up}')
        self.store_slot_from(self.temp(8), lambda: (
            self.load_slot(self.temp(8)), self.const(1),
            self.emit('ADDI4')))
        # Mantissa overflow (all-ones rounding up) carries into the
        # exponent: 2^24 becomes 2^23 with exponent + 1.
        self.load_slot(self.temp(8)); self.const(0x1000000)
        self.emit(f'NEI4 {have_mant}')
        self.store_slot_from(self.temp(8), lambda: self.const(0x800000))
        self.store_slot_from(self.temp(7), lambda: (
            self.load_slot(self.temp(7)), self.const(1),
            self.emit('ADDI4')))
        self.emit(f'LABEL {have_mant}')
        self.store_slot_from(a, lambda: (
            self.load_slot(self.temp(9)),
            self.load_slot(self.temp(7)), self.const(23),
            self.emit('LSHI4'), self.emit('BORI4'),
            self.load_slot(self.temp(8)), self.const(0x7FFFFF),
            self.emit('BANDI4'), self.emit('BORI4')))
        self.emit(f'LABEL {done}')

    def trunc_sat_f32(self, a, unsigned):
        """Bit-level truncating float->int with saturation. a = value slot,
        result overwrites a. Temps 0..5."""
        # t0 = bits, t1 = sign, t2 = exp_field, t3 = mantissa, t4 = result mag
        self.copy_slots(a, self.temp(0), 1)
        done = self.new_label(); zero = self.new_label(); sat = self.new_label()
        # NaN check: exp==255 and mantissa != 0 -> 0 ; inf -> saturate by sign
        self.store_slot_from(self.temp(2), lambda: (
            self.load_slot(self.temp(0)), self.const(23), self.emit('RSHU4'),
            self.const(0xFF), self.emit('BANDI4')))
        self.store_slot_from(self.temp(3), lambda: (
            self.load_slot(self.temp(0)), self.const(0x7FFFFF), self.emit('BANDI4')))
        not_special = self.new_label()
        self.load_slot(self.temp(2)); self.const(255)
        self.emit(f'NEI4 {not_special}')
        self.load_slot(self.temp(3)); self.const(0)
        self.emit(f'EQI4 {sat}')       # inf
        self.emit(f'CNSTI4 {zero}'); self.emit('JUMPV')  # NaN
        self.emit(f'LABEL {not_special}')
        # exp = field - 127 in t2
        self.store_slot_from(self.temp(2), lambda: (
            self.load_slot(self.temp(2)), self.const(127), self.emit('SUBI4')))
        # exp < 0 -> 0
        self.load_slot(self.temp(2)); self.const(0)
        self.emit(f'LTI4 {zero}')
        # exp >= 31 (signed) / 32 (unsigned) -> saturate
        self.load_slot(self.temp(2)); self.const(32 if unsigned else 31)
        self.emit(f'GEI4 {sat}')
        # mantissa with implicit bit in t3
        self.store_slot_from(self.temp(3), lambda: (
            self.load_slot(self.temp(3)), self.const(0x800000), self.emit('BORI4')))
        # mag = exp <= 23 ? mant >> (23-exp) : mant << (exp-23)
        shl_l = self.new_label(); have_mag = self.new_label()
        self.load_slot(self.temp(2)); self.const(23)
        self.emit(f'GTI4 {shl_l}')
        self.store_slot_from(self.temp(4), lambda: (
            self.load_slot(self.temp(3)),
            self.const(23), self.load_slot(self.temp(2)), self.emit('SUBI4'),
            self.emit('RSHU4')))
        self.emit(f'CNSTI4 {have_mag}'); self.emit('JUMPV')
        self.emit(f'LABEL {shl_l}')
        self.store_slot_from(self.temp(4), lambda: (
            self.load_slot(self.temp(3)),
            self.load_slot(self.temp(2)), self.const(23), self.emit('SUBI4'),
            self.emit('LSHI4')))
        self.emit(f'LABEL {have_mag}')
        # sign
        neg_l = self.new_label()
        self.load_slot(self.temp(0)); self.const(0)
        self.emit(f'LTI4 {neg_l}')
        self.copy_slots(self.temp(4), a, 1)
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {neg_l}')
        if unsigned:
            self.store_slot_from(a, lambda: self.const(0))
        else:
            self.store_slot_from(a, lambda: (
                self.const(0), self.load_slot(self.temp(4)), self.emit('SUBI4')))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {sat}')
        if unsigned:
            # negative inf/large -> 0, positive -> 0xFFFFFFFF
            sat_neg = self.new_label()
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'LTI4 {sat_neg}')
            self.store_slot_from(a, lambda: self.const(-1))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {sat_neg}')
            self.store_slot_from(a, lambda: self.const(0))
        else:
            sat_neg = self.new_label()
            self.load_slot(self.temp(0)); self.const(0)
            self.emit(f'LTI4 {sat_neg}')
            self.store_slot_from(a, lambda: self.const(2147483647))
            self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
            self.emit(f'LABEL {sat_neg}')
            self.store_slot_from(a, lambda: self.const(-2147483648))
        self.emit(f'CNSTI4 {done}'); self.emit('JUMPV')
        self.emit(f'LABEL {zero}')
        self.store_slot_from(a, lambda: self.const(0))
        self.emit(f'LABEL {done}')


def main():
    inp, outp = sys.argv[1], sys.argv[2]
    memory_size = int(sys.argv[3]) if len(sys.argv) > 3 else None
    m = parse(open(inp, 'rb').read())
    t = Translator(m, memory_size)
    try:
        asm = t.translate()
    except TranslateError as e:
        print(f'TRANSLATE-ERROR: {e}', file=sys.stderr)
        sys.exit(3)
    open(outp, 'w').write(asm)
    ops = sum(len(body) for _locals, body in m.codes)
    print(f'wrote {outp}: {len(asm)} bytes, {asm.count(chr(10))} lines, '
          f'wasm ops {ops}, reserved {t.heap_base}..{t.reserved_end}')

if __name__ == '__main__':
    main()
