#!/usr/bin/env python3
"""Prebake top-down BSP geometry JSON (floors+walls) for the map panel.
Usage: gen_map.py <map.bsp> <out.json>

Floors (normal z>0.3) filled shaded by height, walls (|nz|<=0.5)
faint outlines, ceilings skipped, SURF_NODRAW/sky/flare faces
filtered. Wall triangles whose longest projected edge is under 48 units
are dropped: patch tessellation emits thousands of slivers
(oa_shouse 17179 walls) that carry no outline information
top-down, while real walls project thin but long.
"""
import json, sys
from bsp import BSP

def triangles(bsp):
    sh, verts, mv = bsp.shaders(), bsp.vertexes(), bsp.meshverts()
    for f in bsp.faces():
        name, sf, _ = sh[f[0]]
        if sf & 0x80 or 'sky' in name or f[2] == 4:
            continue
        n = (f[21], f[22], f[23])
        if f[2] in (1, 3):
            base = f[3]
            if f[6] >= 3:
                idx = [base + mv[f[5] + k] for k in range(f[6])]
                for k in range(0, len(idx) - 2, 3):
                    yield [verts[i][:3] for i in idx[k:k+3]], n
            else:
                pts = [verts[base + k][:3] for k in range(f[4])]
                for k in range(1, len(pts) - 1):
                    yield [pts[0], pts[k], pts[k+1]], n
        elif f[2] == 2:  # Bezier patch, 4x4 tessellation
            w, h, base = f[24], f[25], f[3]
            ctrl = [[verts[base + j*w + i][:3] for i in range(w)] for j in range(h)]
            bez = lambda p, t: tuple((1-t)**2*p[0][c] + 2*(1-t)*t*p[1][c] + t*t*p[2][c] for c in range(3))
            for sj in range(0, h - 2, 2):
                for si in range(0, w - 2, 2):
                    grid = []
                    for tj in range(5):
                        row = []
                        for ti in range(5):
                            u, v = ti/4, tj/4
                            rows = [bez(ctrl[sj+r][si:si+3], u) for r in range(3)]
                            row.append(bez(rows, v))
                        grid.append(row)
                    for j in range(4):
                        for i in range(4):
                            for tri in ([grid[j][i], grid[j][i+1], grid[j+1][i+1]],
                                        [grid[j][i], grid[j+1][i+1], grid[j+1][i]]):
                                a = [tri[1][c]-tri[0][c] for c in range(3)]
                                b = [tri[2][c]-tri[0][c] for c in range(3)]
                                cr = (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])
                                ln = (sum(x*x for x in cr) ** 0.5) or 1
                                yield tri, tuple(x/ln for x in cr)

def main():
    b = BSP(sys.argv[1])
    model = b.models()[0]
    floors, walls = [], []
    for pts, n in triangles(b):
        z = sum(p[2] for p in pts) / 3
        tri = [round(c) for p in pts for c in (p[0], p[1])]
        if n[2] > 0.3:
            floors.append([round(z)] + tri)
        elif abs(n[2]) <= 0.5:
            x1, y1, x2, y2, x3, y3 = tri
            longest = max((x2-x1)**2 + (y2-y1)**2,
                          (x3-x2)**2 + (y3-y2)**2,
                          (x1-x3)**2 + (y1-y3)**2) ** 0.5
            if longest >= 48:
                walls.append([round(z)] + tri)
    floors.sort()
    out = {"bounds": [model[0], model[1], model[3], model[4]],
           "zlo": model[2], "zhi": model[5], "floors": floors, "walls": walls}
    json.dump(out, open(sys.argv[2], "w"))
    print(sys.argv[2], "floors", len(floors), "walls", len(walls))

if __name__ == "__main__":
    main()
