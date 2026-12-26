"""Minimal wasm binary parser (stdlib only) for the M0 spike census/translator."""
import struct
from collections import Counter

VALTYPES = {0x7F: 'i32', 0x7E: 'i64', 0x7D: 'f32', 0x7C: 'f64', 0x7B: 'v128',
            0x70: 'funcref', 0x6F: 'externref'}

class Reader:
    def __init__(self, data, pos=0, end=None):
        self.d = data; self.p = pos; self.end = len(data) if end is None else end
    def byte(self):
        b = self.d[self.p]; self.p += 1; return b
    def bytes(self, n):
        b = self.d[self.p:self.p+n]; self.p += n; return b
    def uleb(self):
        r = 0; s = 0
        while True:
            b = self.byte(); r |= (b & 0x7F) << s; s += 7
            if not b & 0x80: return r
    def sleb(self, bits=64):
        r = 0; s = 0
        while True:
            b = self.byte(); r |= (b & 0x7F) << s; s += 7
            if not b & 0x80:
                if b & 0x40: r |= -(1 << s)
                return r
    def name(self):
        n = self.uleb(); return self.bytes(n).decode('utf-8', 'replace')
    def valtype(self):
        b = self.byte()
        if b in VALTYPES: return VALTYPES[b]
        # heap types / indexed ref types: rewind one and read sleb
        self.p -= 1
        v = self.sleb(33)
        return f'ref({v})'
    def limits(self):
        flags = self.uleb(); lo = self.uleb()
        hi = self.uleb() if flags & 1 else None
        return (flags, lo, hi)
    def expr(self):
        """Read a constant expr; return list of (opname, immediates)."""
        ops = []
        while True:
            op = decode_op(self)
            if op[0] == 'end': break
            ops.append(op)
        return ops

# opcode -> (name, immediate kinds)
# kinds: blocktype, u32, i32, i64, f32, f64, memarg, lane, bytes, brtable,
#        callindirect, memidx, typeidx+memidx, heaptype, reftype, two_u32, catch etc.
OPS = {}
def _def(table):
    for code, spec in table.items():
        OPS[code] = spec
_def({
 0x00:('unreachable',),0x01:('nop',),0x02:('block','blocktype'),0x03:('loop','blocktype'),
 0x04:('if','blocktype'),0x05:('else',),0x06:('try','blocktype'),0x07:('catch','u32'),
 0x08:('throw','u32'),0x09:('rethrow','u32'),0x0A:('return',),0x0B:('end',),
 0x0C:('br','u32'),0x0D:('br_if','u32'),0x0E:('br_table','brtable'),
 0x0F:('return',),0x10:('call','u32'),0x11:('call_indirect','callindirect'),
 0x12:('return_call','u32'),0x13:('return_call_indirect','callindirect'),
 0x14:('call_ref','u32'),0x15:('return_call_ref','u32'),
 0x18:('delegate','u32'),0x19:('catch_all',),
 0x1A:('drop',),0x1B:('select',),0x1C:('select_t','select_t'),
 0x20:('local.get','u32'),0x21:('local.set','u32'),0x22:('local.tee','u32'),
 0x23:('global.get','u32'),0x24:('global.set','u32'),
 0x25:('table.get','u32'),0x26:('table.set','u32'),
 0x28:('i32.load','memarg'),0x29:('i64.load','memarg'),0x2A:('f32.load','memarg'),
 0x2B:('f64.load','memarg'),0x2C:('i32.load8_s','memarg'),0x2D:('i32.load8_u','memarg'),
 0x2E:('i32.load16_s','memarg'),0x2F:('i32.load16_u','memarg'),
 0x30:('i64.load8_s','memarg'),0x31:('i64.load8_u','memarg'),
 0x32:('i64.load16_s','memarg'),0x33:('i64.load16_u','memarg'),
 0x34:('i64.load32_s','memarg'),0x35:('i64.load32_u','memarg'),
 0x36:('i32.store','memarg'),0x37:('i64.store','memarg'),0x38:('f32.store','memarg'),
 0x39:('f64.store','memarg'),0x3A:('i32.store8','memarg'),0x3B:('i32.store16','memarg'),
 0x3C:('i64.store8','memarg'),0x3D:('i64.store16','memarg'),0x3E:('i64.store32','memarg'),
 0x3F:('memory.size','memidx'),0x40:('memory.grow','memidx'),
 0x41:('i32.const','i32'),0x42:('i64.const','i64'),0x43:('f32.const','f32'),0x44:('f64.const','f64'),
})
_NAMES_45 = """i32.eqz i32.eq i32.ne i32.lt_s i32.lt_u i32.gt_s i32.gt_u i32.le_s i32.le_u
i32.ge_s i32.ge_u i64.eqz i64.eq i64.ne i64.lt_s i64.lt_u i64.gt_s i64.gt_u i64.le_s i64.le_u
i64.ge_s i64.ge_u f32.eq f32.ne f32.lt f32.gt f32.le f32.ge f64.eq f64.ne f64.lt f64.gt
f64.le f64.ge i32.clz i32.ctz i32.popcnt i32.add i32.sub i32.mul i32.div_s i32.div_u
i32.rem_s i32.rem_u i32.and i32.or i32.xor i32.shl i32.shr_s i32.shr_u i32.rotl i32.rotr
i64.clz i64.ctz i64.popcnt i64.add i64.sub i64.mul i64.div_s i64.div_u i64.rem_s i64.rem_u
i64.and i64.or i64.xor i64.shl i64.shr_s i64.shr_u i64.rotl i64.rotr
f32.abs f32.neg f32.ceil f32.floor f32.trunc f32.nearest f32.sqrt f32.add f32.sub f32.mul
f32.div f32.min f32.max f32.copysign f64.abs f64.neg f64.ceil f64.floor f64.trunc f64.nearest
f64.sqrt f64.add f64.sub f64.mul f64.div f64.min f64.max f64.copysign
i32.wrap_i64 i32.trunc_f32_s i32.trunc_f32_u i32.trunc_f64_s i32.trunc_f64_u
i64.extend_i32_s i64.extend_i32_u i64.trunc_f32_s i64.trunc_f32_u i64.trunc_f64_s i64.trunc_f64_u
f32.convert_i32_s f32.convert_i32_u f32.convert_i64_s f32.convert_i64_u f32.demote_f64
f64.convert_i32_s f64.convert_i32_u f64.convert_i64_s f64.convert_i64_u f64.promote_f32
i32.reinterpret_f32 i64.reinterpret_f64 f32.reinterpret_i32 f64.reinterpret_i64""".split()
for _i, _n in enumerate(_NAMES_45):
    OPS[0x45 + _i] = (_n,)
_def({
 0xC0:('i32.extend8_s',),0xC1:('i32.extend16_s',),0xC2:('i64.extend8_s',),
 0xC3:('i64.extend16_s',),0xC4:('i64.extend32_s',),
 0xD0:('ref.null','heaptype'),0xD1:('ref.is_null',),0xD2:('ref.func','u32'),
 0xD3:('ref.eq',),0xD4:('ref.as_non_null',),0xD5:('br_on_null','u32'),
 0xD6:('br_on_non_null','u32'),
})
FC_OPS = {
 0:('i32.trunc_sat_f32_s',),1:('i32.trunc_sat_f32_u',),2:('i32.trunc_sat_f64_s',),
 3:('i32.trunc_sat_f64_u',),4:('i64.trunc_sat_f32_s',),5:('i64.trunc_sat_f32_u',),
 6:('i64.trunc_sat_f64_s',),7:('i64.trunc_sat_f64_u',),
 8:('memory.init','dataidx_memidx'),9:('data.drop','u32'),10:('memory.copy','two_memidx'),
 11:('memory.fill','memidx'),12:('table.init','elemidx_tableidx'),13:('elem.drop','u32'),
 14:('table.copy','two_u32'),15:('table.grow','u32'),16:('table.size','u32'),17:('table.fill','u32'),
}

def decode_op(r):
    b = r.byte()
    if b == 0xFC:
        sub = r.uleb()
        name, *kinds = FC_OPS.get(sub, (f'fc.{sub}',))
        return (name,) + tuple(read_imm(r, k) for k in kinds)
    if b == 0xFD:
        sub = r.uleb()
        # SIMD: lane ops 21.. etc; approximate immediates for census purposes
        if sub in (0,1,2,3,4,5,6,7,8,9,10,11,92,93):  # v128 load/store memarg
            return (f'v128.mem.{sub}', read_imm(r, 'memarg'))
        if sub == 12:
            return ('v128.const', r.bytes(16))
        if sub == 13:
            return ('i8x16.shuffle', r.bytes(16))
        if 21 <= sub <= 34 or sub in (84,85,86,87,88,89,90,91):
            return (f'v128.lane.{sub}', r.byte())
        return (f'v128.{sub}',)
    if b == 0xFB:
        sub = r.uleb(); return (f'gc.{sub}',)
    if b == 0xFE:
        sub = r.uleb()
        if sub in (0x00,0x01,0x02,0x03): return (f'atomic.notify/wait.{sub}', read_imm(r,'memarg'))
        if sub == 0x10: return ('atomic.fence', r.byte())
        return (f'atomic.{sub}', read_imm(r,'memarg'))
    spec = OPS.get(b)
    if spec is None:
        raise ValueError(f'unknown opcode 0x{b:02x} at {r.p-1}')
    name, *kinds = spec
    return (name,) + tuple(read_imm(r, k) for k in kinds)

def read_imm(r, kind):
    if kind == 'u32': return r.uleb()
    if kind == 'i32': return r.sleb(32)
    if kind == 'i64': return r.sleb(64)
    if kind == 'f32': return struct.unpack('<f', r.bytes(4))[0]
    if kind == 'f64': return struct.unpack('<d', r.bytes(8))[0]
    if kind == 'memarg':
        align = r.uleb(); offset = r.uleb(); return (align, offset)
    if kind == 'blocktype':
        v = r.sleb(33); return v
    if kind == 'brtable':
        n = r.uleb(); targets = [r.uleb() for _ in range(n)]; default = r.uleb()
        return (targets, default)
    if kind == 'callindirect':
        t = r.uleb(); table = r.uleb(); return (t, table)
    if kind == 'memidx': return r.uleb()
    if kind == 'two_memidx': return (r.uleb(), r.uleb())
    if kind == 'dataidx_memidx': return (r.uleb(), r.uleb())
    if kind == 'elemidx_tableidx': return (r.uleb(), r.uleb())
    if kind == 'two_u32': return (r.uleb(), r.uleb())
    if kind == 'heaptype': return r.sleb(33)
    if kind == 'select_t':
        n = r.uleb(); return [r.valtype() for _ in range(n)]
    raise ValueError(f'imm kind {kind}')

class Module:
    pass

def parse(data):
    assert data[:4] == b'\0asm', 'not wasm'
    m = Module(); m.raw = data
    m.version = struct.unpack('<I', data[4:8])[0]
    m.sections = []; m.types = []; m.imports = []; m.func_types = []
    m.tables = []; m.memories = []; m.globals = []; m.exports = []
    m.elements = []; m.codes = []; m.datas = []; m.custom = []
    m.start = None; m.datacount = None
    r = Reader(data, 8)
    while r.p < len(data):
        sid = r.byte(); size = r.uleb(); start = r.p; end = start + size
        m.sections.append((sid, size))
        sr = Reader(data, start, end)
        if sid == 0:
            nm = sr.name(); m.custom.append((nm, data[sr.p:end]))
        elif sid == 1:
            for _ in range(sr.uleb()):
                form = sr.byte()
                if form == 0x60:
                    params = [sr.valtype() for _ in range(sr.uleb())]
                    results = [sr.valtype() for _ in range(sr.uleb())]
                    m.types.append((params, results))
                else:
                    m.types.append(('form', form)); sr.p = end; break
        elif sid == 2:
            for _ in range(sr.uleb()):
                mod = sr.name(); nm = sr.name(); kind = sr.byte()
                if kind == 0: desc = sr.uleb()
                elif kind == 1:
                    et = sr.valtype(); desc = (et, sr.limits())
                elif kind == 2: desc = sr.limits()
                elif kind == 3: desc = (sr.valtype(), sr.byte())
                else: desc = None
                m.imports.append((mod, nm, kind, desc))
        elif sid == 3:
            m.func_types = [sr.uleb() for _ in range(sr.uleb())]
        elif sid == 4:
            for _ in range(sr.uleb()):
                et = sr.valtype(); m.tables.append((et, sr.limits()))
        elif sid == 5:
            m.memories = [sr.limits() for _ in range(sr.uleb())]
        elif sid == 6:
            for _ in range(sr.uleb()):
                t = sr.valtype(); mut = sr.byte(); init = sr.expr()
                m.globals.append((t, mut, init))
        elif sid == 7:
            for _ in range(sr.uleb()):
                nm = sr.name(); kind = sr.byte(); idx = sr.uleb()
                m.exports.append((nm, kind, idx))
        elif sid == 8:
            m.start = sr.uleb()
        elif sid == 9:
            for _ in range(sr.uleb()):
                flags = sr.uleb()
                if flags == 0:
                    off = sr.expr(); items = [sr.uleb() for _ in range(sr.uleb())]
                    m.elements.append((flags, 0, off, items))
                elif flags == 1:
                    ek = sr.byte(); items = [sr.uleb() for _ in range(sr.uleb())]
                    m.elements.append((flags, None, None, items))
                elif flags == 2:
                    table = sr.uleb(); off = sr.expr(); ek = sr.byte()
                    items = [sr.uleb() for _ in range(sr.uleb())]
                    m.elements.append((flags, table, off, items))
                elif flags == 3:
                    ek = sr.byte(); items = [sr.uleb() for _ in range(sr.uleb())]
                    m.elements.append((flags, None, None, items))
                elif flags == 4:
                    off = sr.expr(); items = [sr.expr() for _ in range(sr.uleb())]
                    m.elements.append((flags, 0, off, items))
                elif flags in (5, 6, 7):
                    if flags == 6:
                        table = sr.uleb(); off = sr.expr()
                    else:
                        table = None; off = None
                    rt = sr.valtype(); items = [sr.expr() for _ in range(sr.uleb())]
                    m.elements.append((flags, table, off, items))
                else:
                    raise ValueError(f'element flags {flags}')
        elif sid == 10:
            for _ in range(sr.uleb()):
                body_size = sr.uleb(); body_end = sr.p + body_size
                locals_ = []
                for _ in range(sr.uleb()):
                    n = sr.uleb(); t = sr.valtype(); locals_.extend([t] * n)
                ops = []
                depth = 0
                while True:
                    op = decode_op(sr); ops.append(op)
                    if op[0] in ('block', 'loop', 'if', 'try'): depth += 1
                    elif op[0] == 'end':
                        if depth == 0: break
                        depth -= 1
                assert sr.p == body_end, (sr.p, body_end)
                m.codes.append((locals_, ops))
        elif sid == 11:
            for _ in range(sr.uleb()):
                flags = sr.uleb()
                if flags == 0:
                    off = sr.expr(); mem = 0
                elif flags == 1:
                    off = None; mem = None
                elif flags == 2:
                    mem = sr.uleb(); off = sr.expr()
                else:
                    raise ValueError(f'data flags {flags}')
                n = sr.uleb(); blob = sr.bytes(n)
                m.datas.append((flags, mem, off, blob))
        elif sid == 12:
            m.datacount = sr.uleb()
        r.p = end
    return m

def census(m):
    ops = Counter(); per_func = []
    for locals_, body in m.codes:
        c = Counter(op[0] for op in body); per_func.append(c); ops.update(c)
    return ops, per_func
