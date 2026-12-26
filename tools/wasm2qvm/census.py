#!/usr/bin/env python3
import sys, os
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from wasmparse import parse, census

SEC = {0:'custom',1:'type',2:'import',3:'function',4:'table',5:'memory',6:'global',
       7:'export',8:'start',9:'element',10:'code',11:'data',12:'datacount'}

def const_val(expr):
    if expr and expr[0][0].endswith('.const'):
        return expr[0][1]
    return expr

def main(path):
    data = open(path, 'rb').read()
    m = parse(data)
    print(f'file: {path} ({len(data)} bytes), version {m.version}')
    print('sections:', ', '.join(f'{SEC.get(s,s)}:{n}' for s, n in m.sections))
    print(f'types ({len(m.types)}):')
    for i, t in enumerate(m.types):
        print(f'  [{i}] {t}')
    print(f'imports ({len(m.imports)}):')
    for mod, nm, kind, desc in m.imports:
        extra = ''
        if kind == 0 and isinstance(desc, int) and desc < len(m.types):
            extra = f' type={m.types[desc]}'
        print(f'  {mod}.{nm} kind={kind} desc={desc}{extra}')
    n_imp_func = sum(1 for i in m.imports if i[2] == 0)
    print(f'functions: {n_imp_func} imported + {len(m.codes)} defined')
    print(f'tables: {m.tables}')
    print(f'memories: {m.memories} (flags,min_pages,max)')
    print(f'globals ({len(m.globals)}):')
    for i, (t, mut, init) in enumerate(m.globals):
        print(f'  [{i}] {t} mut={mut} init={const_val(init)}')
    print(f'exports: {m.exports}')
    print(f'start: {m.start}, datacount: {m.datacount}')
    print(f'elements ({len(m.elements)}):')
    for flags, table, off, items in m.elements:
        print(f'  flags={flags} table={table} offset={const_val(off) if off else None} items={items}')
    print(f'data segments ({len(m.datas)}):')
    total = 0
    for flags, mem, off, blob in m.datas:
        total += len(blob)
        print(f'  flags={flags} mem={mem} offset={const_val(off) if off else None} len={len(blob)}')
    print(f'  total data bytes: {total}')
    for nm, blob in m.custom:
        print(f'custom section {nm!r}: {len(blob)} bytes {blob[:120]!r}')
    ops, per_func = census(m)
    print(f'opcode census: {sum(ops.values())} ops, {len(ops)} distinct')
    for name, n in ops.most_common():
        print(f'  {name}: {n}')
    def group(pred, label):
        sel = {k: v for k, v in ops.items() if pred(k)}
        print(f'{label}: {sum(sel.values())} {dict(sorted(sel.items()))}')
    group(lambda k: k.startswith('i64') or k in ('i32.wrap_i64',), 'i64 ops')
    group(lambda k: k.startswith('f64') or 'f64' in k, 'f64 ops')
    group(lambda k: k.startswith('f32') or 'f32' in k, 'f32 ops')
    group(lambda k: k.startswith('memory.'), 'bulk-memory ops')
    group(lambda k: 'extend' in k and 's' in k, 'sign-extension ops')
    group(lambda k: 'trunc_sat' in k, 'saturating-trunc ops')
    group(lambda k: k.startswith('v128') or k.startswith('i8x16'), 'simd ops')
    group(lambda k: k.startswith('gc.') or k.startswith('ref.') or k.startswith('table.'), 'ref/gc/table ops')
    group(lambda k: k.startswith('atomic'), 'atomic ops')
    multi = [t for t in m.types if isinstance(t, tuple) and len(t) == 2 and len(t[1]) > 1]
    print(f'multi-value result types: {multi}')
    for i, c in enumerate(per_func):
        print(f'func[{n_imp_func+i}] type={m.types[m.func_types[i]]} locals={m.codes[i][0]} ops={sum(c.values())}')

if __name__ == '__main__':
    main(sys.argv[1])
