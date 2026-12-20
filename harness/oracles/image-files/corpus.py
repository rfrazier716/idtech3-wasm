"""Picture files for the image oracle: whole ones of every kind, then the same
ones damaged. All from one seed, so every run has the same files."""
import random
import struct
import zlib

CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}
DEPTHS = {0: (1, 2, 4, 8, 16), 2: (8, 16), 3: (1, 2, 4, 8), 4: (8, 16), 6: (8, 16)}
ADAM7 = [(0, 8, 0, 8), (4, 8, 0, 8), (0, 4, 4, 8), (2, 4, 0, 4), (0, 2, 2, 4), (1, 2, 0, 2), (0, 1, 1, 2)]


def noise(r, size):
    """Bytes that are sometimes smooth, sometimes repeated, sometimes random."""
    kind = r.randrange(4)
    if kind == 0:
        return r.randbytes(size)
    if kind == 1:
        return bytes(r.choice((0, 255, 7)) for _ in range(size))
    if kind == 2:
        step = r.randrange(1, 9)
        return bytes((i // step) & 255 for i in range(size))
    part = r.randbytes(r.randrange(1, 9))
    return (part * (size // len(part) + 1))[:size]


def side(r):
    return r.choice((1, 2, 3, 4, 5, 7, 8, 9, 16, 17, r.randrange(1, 70)))


def chunk(name, body):
    return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))


def filtered(r, rows, step):
    out, above = bytearray(), None
    fixed = r.choice((None, 0, 1, 2, 3, 4))
    for row in rows:
        above = above or bytes(len(row))
        kind = r.randrange(5) if fixed is None else fixed
        out.append(kind)
        for i, value in enumerate(row):
            a = row[i - step] if i >= step else 0
            b = above[i]
            c = above[i - step] if i >= step else 0
            p = a + b - c
            paeth = min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]
            out.append((value - (0, a, b, (a + b) // 2, paeth)[kind]) & 255)
        above = row
    return bytes(out)


def png(r, color, depth, interlaced, extra=None):
    width, height = side(r), side(r)
    bits = CHANNELS[color] * depth
    raw = b""
    for x, dx, y, dy in ADAM7 if interlaced else [(0, 1, 0, 1)]:
        columns, rows = max(0, -(-(width - x) // dx)), max(0, -(-(height - y) // dy))
        length = (columns * bits + 7) // 8
        data = noise(r, length * rows)
        if data:
            raw += filtered(r, [data[i * length:][:length] for i in range(rows)], max(1, bits // 8))
            last = data[-max(1, bits // 8):]
    if extra == "long":
        raw += b"\0"
    if extra == "short":
        raw = raw[:-1]
    if extra == "filter":
        raw = bytes([r.randrange(5, 256)]) + raw[1:]
    packer = zlib.compressobj(r.choice((0, 1, 6, 9)), zlib.DEFLATED, r.choice((9, 15)), 8,
                              r.choice((zlib.Z_DEFAULT_STRATEGY, zlib.Z_FIXED, zlib.Z_HUFFMAN_ONLY, zlib.Z_RLE)))
    packed = packer.compress(raw) + packer.flush()

    before, between, behind = b"", b"", b""
    if r.random() < 0.3:
        before += chunk(b"tEXt", noise(r, r.randrange(1, 40)))
    if color == 3:
        colors = r.choice((256, 1 << depth, r.randrange(1, (1 << depth) + 1)))
        before += chunk(b"PLTE", noise(r, 3 * colors))
    if extra == "hole":
        if color == 3:
            hole = noise(r, r.choice((1, 2, 1 << depth, 256)))
        elif depth == 16:
            hole = last
        else:
            value = last if depth == 8 else bytes([last[0] & ((1 << depth) - 1)])
            hole = b"".join(bytes([r.choice((0, 9)), v]) for v in value)
        if r.random() < 0.8:
            between = chunk(b"tRNS", hole)
        else:
            behind = chunk(b"tRNS", hole)
    if extra == "wrong hole":
        between = chunk(b"tRNS", noise(r, r.choice((1, 3, 7, 257))))
    if extra == "empty chunk":
        between = chunk(r.choice((b"tEXt", b"tRNS", b"IDAT")), b"")
    parts, rest = b"", packed
    while rest:
        size = r.choice((len(rest), r.randrange(1, len(rest) + 1)))
        parts += chunk(b"IDAT", rest[:size])
        rest = rest[size:]
        if extra == "gap" and rest:
            parts += chunk(b"tEXt", b"gap")
    end = b"" if extra == "no end" else chunk(b"IEND", b"")
    header = struct.pack(">IIBBBBB", width, height, depth, color, 0, 0, interlaced)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + before + between + parts + behind + end


def tga(r, kind, depth, flags=0, note=b""):
    width, height = side(r), side(r)
    if kind == 10:
        size, area, data, done = depth // 8, width * height, b"", 0
        while done < area:
            run = r.randrange(1, 129)
            if r.random() < 0.5:
                data += bytes([0x80 | run - 1]) + r.randbytes(size)
            else:
                data += bytes([run - 1]) + noise(r, run * size)
            done += run
    else:
        data = noise(r, width * height * depth // 8)
    return struct.pack("<BBBHHBHHHHBB", len(note), 0, kind, r.randrange(9), 0, 0, 3, 4, width, height,
                       depth, flags) + note + data + r.randbytes(r.choice((0, 0, 26)))


def bmp(r, depth):
    width, height = side(r), side(r)
    palette = noise(r, 1024) if depth == 8 else b""
    gap = r.randbytes(r.choice((0, 0, 5)))
    data = noise(r, width * height * depth // 8) + bytes(r.choice((0, 3)))
    offset = 54 + len(palette) + len(gap)
    name = r.choice((b"BM", b"BM", b"BX", b"XM"))
    return struct.pack("<2sIIIIiiHHIIIIII", name, offset + len(data), 0, offset, 40, width,
                       r.choice((1, -1)) * height, 1, depth, 0, 0, 0, 0, 0, 0) + palette + gap + data


def pcx(r, size=None):
    width, height = size or (side(r), side(r))
    area, data, done = width * height, b"", 0
    while done < area:
        run = r.randrange(0, 64)
        if r.random() < 0.5:
            data += bytes([0xC0 | run, r.randrange(256)])
            done += run
        else:
            data += bytes([r.randrange(0xC0)])
            done += 1
    header = struct.pack("<BBBBHHHHHH", 10, 5, 1, 8, 0, 0, width - 1, height - 1, 0, 0)
    header = (header + bytes(49) + struct.pack("<BH", 1, width & 0xffff)).ljust(128, b"\0")
    return header + data + r.choice((b"", b"gap")) + b"\x0c" + noise(r, 768)


def damaged(r, kind, data):
    data = bytearray(data)
    way = r.randrange(5)
    header = {"png": 33, "tga": 18, "bmp": 54, "pcx": 128}[kind]
    if way == 0:
        return bytes(data[:r.randrange(len(data) + 1)])
    if way == 1:
        return bytes(data[:r.randrange(min(len(data), header + 2))])
    for _ in range(r.choice((1, 1, 2, 5))):
        low = 8 if kind == "png" else 0
        at = r.randrange(low, min(header, len(data))) if way == 2 else r.randrange(low, len(data))
        data[at] = r.choice((data[at] ^ 1 << r.randrange(8), r.randrange(256), 0, 1, 255))
    if kind == "bmp" and data[28] == 16 and data[29] == 0:
        data[28] = 24  # see README.md
    return bytes(data)


def corpus(seed, rounds):
    """Pairs of a name and the contents of the file."""
    r = random.Random(seed)
    whole = []
    for _ in range(rounds):
        for color, depths in DEPTHS.items():
            for depth in depths:
                for interlaced in (0, 1):
                    whole.append(("png", png(r, color, depth, interlaced)))
                    if color in (0, 2, 3):
                        whole.append(("png", png(r, color, depth, interlaced, "hole")))
                extra = r.choice(("long", "short", "filter", "wrong hole", "empty chunk", "gap", "no end"))
                whole.append(("png", png(r, color, depth, r.randrange(2), extra)))
        for kind, depth in ((2, 24), (2, 32), (3, 8), (3, 24), (3, 32), (10, 24), (10, 32)):
            whole.append(("tga", tga(r, kind, depth)))
            whole.append(("tga", tga(r, kind, depth, r.choice((0x20, 0x28, 8, 0x10)), b"a note")))
        for kind, depth in ((3, 16), (3, 4), (1, 8), (2, 16), (10, 16), (11, 8)):
            whole.append(("tga", tga(r, kind, depth)))
        for depth in (8, 24, 32, 1, 4, 48):
            whole.append(("bmp", bmp(r, depth)))
            whole.append(("bmp", bmp(r, depth)))
        whole += [("pcx", pcx(r)) for _ in range(6)]
    whole += [("pcx", pcx(r, size)) for size in ((1023, 2), (1024, 2), (2, 1023), (2, 1024), (65536, 3), (3, 65536))]
    files = [(f"whole/{i}.{kind}", data) for i, (kind, data) in enumerate(whole)]
    for i, (kind, data) in enumerate(whole):
        for j in range(6):
            files.append((f"damaged/{i}-{j}.{kind}", damaged(r, kind, data)))
    return files
